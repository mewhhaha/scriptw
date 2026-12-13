use super::*;
use crate::gc_types::{
    BigIntLimbArray, BigIntValue, BigIntValueSchema, CodeUnitArray, CompletionLocals,
    FunctionObject, FunctionObjectSchema, GcLocal, I32Local, I64Local, ProxyCallCapability,
    ProxyObject, ProxyObjectSchema, RuntimeSchema, StringValue, StringValueSchema, SymbolValue,
    ValueLocals,
};
use crate::runtime_helpers::RuntimeHelperPropertyKeyParameter;
use scriptw_ir::NativeErrorKind;
use scriptw_ir::StaticRegExpCompilation;
use scriptw_ir::{AbruptCapability, NormalResult};

mod bigint_equality;
mod coercive_add;
mod has_instance;
mod int32_domain;
pub(crate) use has_instance::ActiveInstanceofRun;
pub(crate) use int32_domain::{Int32Expression, Int32Signedness};
mod intrinsic_installation_key;
pub(crate) use intrinsic_installation_key::IntrinsicInstallationKey;
mod loose_equality;
mod number_remainder;
pub(crate) mod number_to_string;
mod packed_choice;
mod property_key_hash;
pub(crate) use property_key_hash::string_property_key_hash;
mod relational_comparison;
mod scalar_number;
mod strict_singleton;
mod string_trim;
mod string_unit_comparison;
pub(crate) use string_trim::EcmaTrimMode;
mod to_object;
mod typeof_comparison;

// Catalog admission and the kernels' operand domains must agree at build time.
const _: () = {
    let mut index = 0;
    while index < SpecOperationIr::ALL.len() {
        let operation = SpecOperationIr::ALL[index];
        let descriptor = operation.descriptor();
        let supported = match operation {
            SpecOperationIr::IsCallable
            | SpecOperationIr::IsConstructor
            | SpecOperationIr::IsPropertyKey
            | SpecOperationIr::ToBoolean => {
                assert!(matches!(
                    descriptor.domain(),
                    scriptw_ir::OperationDomain::Value
                ));
                true
            }
            SpecOperationIr::SameValue
            | SpecOperationIr::SameValueZero
            | SpecOperationIr::StrictEqualityComparison => {
                assert!(matches!(
                    descriptor.domain(),
                    scriptw_ir::OperationDomain::ValuePair
                ));
                true
            }
            _ => false,
        };
        let infallible_boolean = matches!(descriptor.normal_result(), NormalResult::Boolean)
            && matches!(descriptor.abrupt(), AbruptCapability::Infallible);
        assert!(
            infallible_boolean == supported,
            "infallible Boolean catalog/kernel drift"
        );
        index += 1;
    }
};

/// A rooted String or Symbol already accepted as an ECMAScript property key.
/// Computed raw values must pass through ToPropertyKey before this owner exists.
#[must_use = "a completed property key must be consumed or cleared"]
pub(crate) struct PropertyKeyLocals {
    value: ValueLocals,
}

impl PropertyKeyLocals {
    pub(crate) fn value(&self) -> &ValueLocals {
        &self.value
    }

    pub(crate) fn from_string(
        schema: &RuntimeSchema,
        string: &GcLocal<StringValue>,
        function: &mut Function,
    ) -> Self {
        let value = schema.reserve_value_local(function);
        value.set_reference(string, schema, function);
        Self { value }
    }

    pub(crate) fn from_symbol(
        schema: &RuntimeSchema,
        symbol: &GcLocal<SymbolValue>,
        function: &mut Function,
    ) -> Self {
        let value = schema.reserve_value_local(function);
        value.set_reference(symbol, schema, function);
        Self { value }
    }

    pub(crate) fn from_helper_parameter(parameter: RuntimeHelperPropertyKeyParameter) -> Self {
        Self {
            value: parameter.into_value(),
        }
    }

    fn from_converted_value(value: ValueLocals) -> Self {
        Self { value }
    }

    pub(crate) fn clear(self, function: &mut Function) {
        self.value.clear(function);
    }
}

/// Keys projected only from an admitted incremental destructuring operation.
/// Its remaining operands stay borrowed from that same opaque operation.
#[must_use = "prepared destructuring keys must reach their operation and be cleared"]
pub(crate) enum ObjectDestructuringOperationKeys<'operation> {
    GetV {
        raw_receiver: &'operation TypedExpr,
        boxed: &'operation TypedExpr,
        key: PropertyKeyLocals,
    },
    Rest {
        boxed: &'operation TypedExpr,
        excluded: Vec<PropertyKeyLocals>,
    },
    PutTarget {
        target: &'operation DestructuringTargetIr,
        value: &'operation TypedExpr,
    },
}

/// The three algorithms differ only in Number equality: NaN and signed zero
/// decisions are mandatory at the shared comparator.
enum NumberEquality {
    Strict,
    SameValue,
    SameValueZero,
}

/// Whether a Number primitive is admitted by a value-to-BigInt conversion.
///
/// `ToBigInt` rejects Number, while the `%BigInt%` function applies the
/// distinct `NumberToBigInt` operation. Keeping that choice in a closed domain
/// makes each caller name its specification policy and makes a new policy an
/// exhaustive-match compile error at the sole Number projection below.
pub(crate) enum BigIntNumberPolicy {
    RejectNumber,
    NumberToBigInt,
}

/// The complete abrupt-routing decision for one tagged `ToPrimitive` use.
///
/// The route is a required argument of the sole tagged emitter. A new caller
/// therefore cannot receive the primitive locals without explicitly choosing
/// what happens to a throw, and a new route must update the exhaustive match
/// in `finish_to_primitive_operation`.
pub(crate) enum ToPrimitiveAbruptRoute {
    /// Route the thrown value in the primitive output locals to the active
    /// in-function handler, or return it when there is no handler.
    ActiveHandler,
    /// Return the current function's completion tuple on throw.
    ReturnCurrentFunction,
}

/// A primitive whose ToPrimitive errors belong to the current function Realm.
///
/// The private producer owns abrupt routing. Consumers either preserve the
/// primitive tag or perform primitive ToString with the same Realm policy;
/// both consume the token and release its locals.
#[must_use = "a current-function-realm primitive must be consumed by a tagged or ToString projection"]
pub(crate) struct CurrentFunctionRealmPrimitiveLocals {
    value: ValueLocals,
}

fn validate_spec_operation_operands(
    operation: SpecOperationIr,
    operand_count: usize,
) -> Result<(), EmitError> {
    if operation.accepts_operand_count(operand_count) {
        return Ok(());
    }

    Err(EmitError::unsupported(format!(
        "unsupported in scriptw wasm-aot first slice: {} expects {}, got {} operands",
        operation.name(),
        operation.operand_domain_description(),
        operand_count,
    )))
}

/// Catalog expressions produce a normal value or throw. Source calls start
/// from an initialized completion; their call owner has already made a
/// source Return the call's Normal value, so both project alike.
#[must_use = "an operation result must be projected and its roots released"]
enum SpecOperationResultLocals {
    Expression(CompletionLocals),
    Call(CompletionLocals),
}

impl SpecOperationResultLocals {
    fn new(operation: SpecOperationIr, schema: &RuntimeSchema, function: &mut Function) -> Self {
        let completion = schema.reserve_completion(function);
        match operation {
            SpecOperationIr::Call | SpecOperationIr::Construct => {
                completion.initialize(function);
                Self::Call(completion)
            }
            _ => {
                // Each non-call arm below writes its whole result before its
                // exit. The catalog excludes statement-shaped abrupt kinds.
                match operation.descriptor().abrupt() {
                    AbruptCapability::Infallible | AbruptCapability::MayThrow => {}
                }
                Self::Expression(completion)
            }
        }
    }

    fn completion(&self) -> &CompletionLocals {
        match self {
            Self::Expression(completion) | Self::Call(completion) => completion,
        }
    }

    fn project(
        self,
        builder: &mut FunctionBuilder<'_>,
        output: &ValueLocals,
        inputs: Vec<ValueLocals>,
        function: &mut Function,
    ) {
        // A catalog result is Normal or Throw. A Call's is too: its owner
        // made a source Return the call's Normal value
        // (`emit_function_or_proxy_call_with_argv`).
        let pending = match self {
            Self::Expression(pending) | Self::Call(pending) => pending,
        };
        // An in-function catch can continue allocating after the Throw
        // edge. Retire temporary roots before leaving their scope.
        let roots = std::iter::once(pending.value())
            .chain(inputs.iter().rev())
            .collect::<Vec<_>>();
        builder.emit_propagate_pending_throw(&pending, &roots, function);
        // Falling through proves the operation's normal result. Its payload
        // belongs to output, not the enclosing StatementList.
        output.copy_from(pending.value(), function);
        pending.clear(function);
        for input in inputs.into_iter().rev() {
            input.clear(function);
        }
    }
}

impl<'a> FunctionBuilder<'a> {
    pub(crate) fn compile_object_destructuring_operation_keys<'operation>(
        &mut self,
        operation: &'operation scriptw_ir::ObjectDestructuringOperationIr,
        function: &mut Function,
    ) -> Result<ObjectDestructuringOperationKeys<'operation>, EmitError> {
        use scriptw_ir::ObjectDestructuringOperationView;

        let schema = self.runtime_schema();
        match operation.use_view() {
            ObjectDestructuringOperationView::GetV {
                raw_receiver,
                boxed,
                key,
            } => {
                let retained = schema.reserve_value_local(function);
                self.compile_expr_to_value(key, &retained, function)?;
                self.emit_propagate_current_throw_if_needed(function);
                Ok(ObjectDestructuringOperationKeys::GetV {
                    raw_receiver,
                    boxed,
                    key: PropertyKeyLocals::from_converted_value(retained),
                })
            }
            ObjectDestructuringOperationView::Rest { boxed, excluded } => {
                let mut keys = Vec::with_capacity(excluded.len());
                for key in excluded {
                    let retained = schema.reserve_value_local(function);
                    self.compile_expr_to_value(key, &retained, function)?;
                    self.emit_propagate_current_throw_if_needed(function);
                    keys.push(PropertyKeyLocals::from_converted_value(retained));
                }
                Ok(ObjectDestructuringOperationKeys::Rest {
                    boxed,
                    excluded: keys,
                })
            }
            ObjectDestructuringOperationView::PutTarget { target, value } => {
                Ok(ObjectDestructuringOperationKeys::PutTarget { target, value })
            }
        }
    }

    fn finish_to_primitive_operation(
        &mut self,
        route: ToPrimitiveAbruptRoute,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.completion().copy_from(result, function);
        match route {
            ToPrimitiveAbruptRoute::ActiveHandler => self.emit_propagate_current_throw(function),
            ToPrimitiveAbruptRoute::ReturnCurrentFunction => {
                self.emit_return_current_completion(function)
            }
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_construct(
        &mut self,
        callee: &TypedExpr,
        args: &[TypedExpr],
        static_regexp_compilation: Option<&StaticRegExpCompilation>,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let target = schema.reserve_value_local(function);
        let result = schema.reserve_completion(function);
        self.compile_expr_to_value(callee, &target, function)?;
        // A constant site binds its compile-time program only when the actual
        // callee is this Realm's %RegExp% (NewTarget is then that callee); the
        // zero arm is the original construction. Its operands are literals.
        let constant_regexp = crate::expressions::ConstantRegExpConstructionSite::of(
            callee,
            args,
            static_regexp_compilation,
        );
        let bound_regexp = match &constant_regexp {
            Some(site) => {
                self.emit_propagate_current_throw_if_needed(function);
                let handled = self.emit_constant_regexp_construction_if_intrinsic(
                    &target, site, output, function,
                )?;
                handled.load(function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, function);
                Some(handled)
            }
            None => None,
        };
        if static_regexp_compilation.is_none()
            && self.try_emit_extended_argument_construct(&target, args, &result, function)?
        {
            self.emit_finish_construct(&result, output, function);
            result.clear(function);
            target.clear(function);
            self.emit_propagate_current_throw_if_needed(function);
            return Ok(());
        }
        let arguments = self.emit_call_args_vector(args, function)?;
        // A retained compilation plan applies to the actual acquired native
        // function only. All operands run before either validation or Call.
        let native_regexp = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(0));
        native_regexp.store(function);
        if static_regexp_compilation.is_some() {
            target.reference().load(function);
            function.instruction(&Instruction::RefTestNonNull(
                schema
                    .reference_type::<FunctionObject>(crate::gc_types::GcNullability::NonNullable)
                    .heap_type,
            ));
            self.open_frame(ControlFrameKind::If, function);
            let callable = schema.reserve_gc_local(function).initialize(
                target.cast_reference::<FunctionObject>(schema, function),
                function,
            );
            let code = schema.reserve_gc_local(function).initialize(
                schema
                    .struct_type::<FunctionObject>()
                    .field(FunctionObjectSchema::CODE)
                    .read(&callable, schema, function)
                    .reference(),
                function,
            );
            let kind = schema.reserve_i32_local(function);
            let builtin = schema.reserve_i32_local(function);
            schema
                .struct_type::<crate::gc_types::ExecutableCode>()
                .field(crate::gc_types::ExecutableCodeSchema::KIND)
                .read(&code, schema, function)
                .store(kind, function);
            schema
                .struct_type::<crate::gc_types::ExecutableCode>()
                .field(crate::gc_types::ExecutableCodeSchema::STANDARD_BUILTIN)
                .read(&code, schema, function)
                .store(builtin, function);
            kind.load(function);
            function.instruction(&Instruction::I32Const(
                crate::gc_types::GcI32Constant::encode(
                    crate::gc_types::ExecutableCodeKind::StandardBuiltin,
                ),
            ));
            function.instruction(&Instruction::I32Eq);
            builtin.load(function);
            function.instruction(&Instruction::I32Const(
                crate::gc_types::GcI32Constant::encode(Some(StandardBuiltinId::RegExpConstructor)),
            ));
            function.instruction(&Instruction::I32Eq);
            function.instruction(&Instruction::I32And);
            native_regexp.store(function);
            schema.release_i32_local(builtin, function);
            schema.release_i32_local(kind, function);
            code.clear(function);
            callable.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        // InvalidSyntax is consumed by the actual native RegExp entry/cache
        // after its source/flags coercions, in the acquired callee's Realm.
        self.emit_function_or_proxy_construct_with_argv(
            &target, &target, &arguments, &result, function,
        )?;
        if let Some(StaticRegExpCompilation::Program(program)) = static_regexp_compilation {
            result.kind().load(function);
            function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
            function.instruction(&Instruction::I32Eq);
            native_regexp.load(function);
            function.instruction(&Instruction::I32And);
            self.open_frame(ControlFrameKind::If, function);
            let regexp = schema.reserve_gc_local(function).initialize(
                result
                    .value()
                    .cast_reference::<crate::gc_types::RegExpObject>(schema, function),
                function,
            );
            self.emit_regexp_program_slots(&regexp, program, function)?;
            regexp.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.emit_finish_construct(&result, output, function);
        schema.release_i32_local(native_regexp, function);
        arguments.clear(function);
        if let Some(handled) = bound_regexp {
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            schema.release_i32_local(handled, function);
        }
        result.clear(function);
        target.clear(function);
        self.emit_propagate_current_throw_if_needed(function);
        Ok(())
    }

    fn emit_finish_construct(
        &mut self,
        result: &CompletionLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        self.completion().copy_from(result, function);
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        output.copy_from(result.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    // Only consume an existing packed result. Packing arbitrary scalar
    // expressions just to test them could allocate a BoxedNumber.
    pub(crate) fn has_packed_operand(&self, operand: &TypedExpr) -> bool {
        let packed_binding = |name: &str| {
            self.lookup_binding(name)
                .is_some_and(|storage| self.binding_storage_prefers_packed(storage))
        };
        match &operand.expr {
            ExprIr::CallIndirect { .. } | ExprIr::MaterializeBinding { .. } => {
                self.has_packed_call_result(operand)
            }
            ExprIr::PropertyRead { .. }
            | ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                ..
            } => self.packed_static_read(operand).is_some(),
            ExprIr::Identifier(name) if name != LEXICAL_THIS_NAME => packed_binding(name),
            ExprIr::This | ExprIr::Identifier(_) => {
                self.lexical_derived_activation.is_none()
                    && self.direct_eval_execution_context_local().is_none()
                    && match self.function_flavor {
                        FunctionFlavor::Ordinary => self
                            .body_entry_locals()
                            .is_some_and(|entry| entry.this_value_eq().is_some()),
                        FunctionFlavor::Arrow => packed_binding(LEXICAL_THIS_NAME),
                    }
            }
            _ => false,
        }
    }

    pub(crate) fn compile_truthy_i32(
        &mut self,
        expr: &TypedExpr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if let ExprIr::CompareNumber { op, lhs, rhs } = &expr.expr {
            return self.compile_number_comparison_i32(*op, lhs, rhs, function);
        }
        if let ExprIr::CompareValue { op, lhs, rhs } = &expr.expr {
            // Ordinary source relations retain the general comparison IR,
            // even for primitive operands. Its existing consumer already
            // returns a canonical i32; no Boolean value is needed here.
            return self.compile_compare_value_i32(*op, lhs, rhs, function);
        }
        if self.try_compile_int32_truthy_i32(expr, function)? {
            return Ok(());
        }
        if self.has_packed_operand(expr) {
            let schema = self.runtime_schema();
            let packed = schema.reserve_eqref_local(function);
            self.emit_compile_expr_to_packed_eq(expr, &packed, function)?;
            self.emit_packed_truthy_i32(&packed, function);
            packed.release(function);
            return Ok(());
        }
        let input = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(expr, &input, function)?;
        if expr.kind == ValueKind::Boolean {
            // The normal value is already Boolean. Retain expression effects
            // and abrupt completion, then consume its canonical scalar rather
            // than dispatching over runtime tags that cannot occur here.
            input.scalar().load(function);
            function.instruction(&Instruction::I64Eqz);
            function.instruction(&Instruction::I32Eqz);
        } else {
            self.compile_truthy_tagged_i32(&input, function)?;
        }
        input.clear(function);
        Ok(())
    }

    /// All GetValue operands are retained before any operation-specific
    /// coercion. Every branch publishes one whole completion.
    pub(crate) fn compile_spec_operation_to_locals(
        &mut self,
        operation: SpecOperationIr,
        operands: &[TypedExpr],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        validate_spec_operation_operands(operation, operands.len())?;
        let direct_comparison = match operation {
            SpecOperationIr::StrictEqualityComparison => {
                self.try_compile_int32_equality_i32(&operands[0], &operands[1], function)?
                    || self.try_compile_typeof_comparison_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
                    || self.try_compile_strict_singleton_comparison_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
                    || self.try_compile_string_unit_comparison_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
                    || self.try_compile_string_literal_equality_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
            }
            SpecOperationIr::IsLooselyEqual => {
                self.try_compile_int32_equality_i32(&operands[0], &operands[1], function)?
                    || self.try_compile_typeof_comparison_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
                    || self.try_compile_loose_nullish_comparison_i32(
                        &operands[0],
                        &operands[1],
                        function,
                    )?
            }
            _ => false,
        };
        if direct_comparison {
            let schema = self.runtime_schema();
            let boolean = schema.reserve_i32_local(function);
            boolean.store(function);
            output.set_boolean(boolean, function);
            schema.release_i32_local(boolean, function);
            return Ok(());
        }
        if self.try_compile_concat_length_get_v(operation, operands, output, function)? {
            return Ok(());
        }
        if self.try_compile_intrinsic_array_get_v(operation, operands, output, function)? {
            return Ok(());
        }
        if self.try_compile_static_get_v(operation, operands, output, function)? {
            return Ok(());
        }
        let schema = self.runtime_schema();
        // A GetV key in the int32 domain keeps its bits for the Array probe;
        // its Number is materialized only on the probe's miss path below.
        let int32_key = match (operation, operands) {
            (SpecOperationIr::GetV, [_, key]) => Int32Expression::of(key),
            _ => None,
        };
        let mut key_bits = None;
        let mut inputs = Vec::with_capacity(operands.len());
        for (position, operand) in operands.iter().enumerate() {
            let value = schema.reserve_value_local(function);
            match &int32_key {
                Some(key) if position == 1 => {
                    let bits = schema.reserve_i32_local(function);
                    self.compile_int32_bits(key, function)?;
                    bits.store(function);
                    key_bits = Some((bits, key.signedness()));
                }
                _ => self.compile_expr_to_value(operand, &value, function)?,
            }
            inputs.push(value);
        }
        // The catalog proves the operation itself cannot throw. Operand
        // evaluation above still retains its ordinary order and Throw exits.
        let descriptor = operation.descriptor();
        if descriptor.normal_result() == NormalResult::Boolean
            && descriptor.abrupt() == AbruptCapability::Infallible
        {
            match operation {
                SpecOperationIr::IsCallable => self.emit_is_callable_i32(&inputs[0], function)?,
                SpecOperationIr::IsConstructor => {
                    self.emit_is_constructor_i32(&inputs[0], function)
                }
                SpecOperationIr::IsPropertyKey => {
                    self.emit_is_property_key_i32(inputs[0].tag(), function)
                }
                SpecOperationIr::ToBoolean => {
                    self.compile_truthy_tagged_i32(&inputs[0], function)?
                }
                SpecOperationIr::SameValue => {
                    self.emit_tagged_payload_same_value_i32(&inputs[0], &inputs[1], function)?
                }
                SpecOperationIr::SameValueZero => {
                    self.emit_tagged_payload_same_value_zero_i32(&inputs[0], &inputs[1], function)?
                }
                SpecOperationIr::StrictEqualityComparison => {
                    self.emit_tagged_payload_equality_i32(&inputs[0], &inputs[1], function)?
                }
                _ => unreachable!("infallible Boolean catalog entry has an emitter"),
            }
            let boolean = schema.reserve_i32_local(function);
            boolean.store(function);
            output.set_boolean(boolean, function);
            schema.release_i32_local(boolean, function);
            for input in inputs.into_iter().rev() {
                input.clear(function);
            }
            return Ok(());
        }
        let result = SpecOperationResultLocals::new(operation, schema, function);
        let pending = result.completion();
        let boolean = schema.reserve_i32_local(function);
        let scalar = schema.reserve_i64_local(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        match operation {
            SpecOperationIr::IsCallable
            | SpecOperationIr::IsConstructor
            | SpecOperationIr::IsPropertyKey
            | SpecOperationIr::ToBoolean
            | SpecOperationIr::SameValue
            | SpecOperationIr::SameValueZero
            | SpecOperationIr::StrictEqualityComparison => {
                unreachable!("infallible Boolean operations returned before completion transport")
            }
            SpecOperationIr::ToPrimitive(hint) => {
                self.emit_tagged_to_primitive_locals_pending(hint, &inputs[0], &pending, function)?;
            }
            SpecOperationIr::ToNumeric => {
                self.emit_value_to_numeric_locals(&inputs[0], &pending, function)?
            }
            SpecOperationIr::ToNumber => {
                self.emit_value_to_number_payload(&inputs[0], &pending, function)?
            }
            SpecOperationIr::ToBigInt => self.emit_value_to_bigint_locals(
                &inputs[0],
                BigIntNumberPolicy::RejectNumber,
                &pending,
                function,
            )?,
            SpecOperationIr::ToString => {
                self.emit_value_to_string_payload(&inputs[0], &pending, function)?
            }
            SpecOperationIr::ToObject => {
                self.emit_value_to_object_locals(&inputs[0], &pending, function)?
            }
            SpecOperationIr::ToPropertyKey => {
                self.emit_value_to_property_key_completion(&inputs[0], &pending, function)?
            }
            SpecOperationIr::ToIntegerOrInfinity => {
                self.emit_value_to_number_payload(&inputs[0], &pending, function)?;
                self.emit_spec_operation_abrupt_exit(&pending, exit, function);
                self.emit_to_integer_or_infinity_number_payload_from_number_payload(
                    pending.value().scalar(),
                    scalar,
                    function,
                );
                pending.value().set_number(scalar, function);
                pending.set_normal(pending.value(), function);
            }
            SpecOperationIr::ToLength | SpecOperationIr::ToIndex => {
                if operation == SpecOperationIr::ToLength {
                    self.emit_to_length_i64_from_value_locals(
                        &inputs[0], scalar, &pending, function,
                    )?;
                } else {
                    self.emit_to_index_i64_from_value_locals(
                        &inputs[0],
                        scalar,
                        RuntimeErrorMessage::TOINDEX_OUT_OF_RANGE,
                        &pending,
                        function,
                    )?;
                }
                self.emit_spec_operation_abrupt_exit(&pending, exit, function);
                scalar.load(function);
                function.instruction(&Instruction::F64ConvertI64U);
                function.instruction(&Instruction::I64ReinterpretF64);
                scalar.store(function);
                pending.value().set_number(scalar, function);
                pending.set_normal(pending.value(), function);
            }
            SpecOperationIr::IsLooselyEqual => {
                self.emit_loose_tagged_equality_i32(&inputs[0], &inputs[1], function)?;
                boolean.store(function);
                pending.value().set_boolean(boolean, function);
                pending.set_normal(pending.value(), function);
            }
            SpecOperationIr::Call => {
                let arguments = self.emit_pre_evaluated_arg_vector(
                    &inputs[2..].iter().collect::<Vec<_>>(),
                    function,
                );
                self.emit_function_or_proxy_call_with_argv(
                    &inputs[0], &inputs[1], &arguments, &pending, function,
                )?;
                arguments.clear(function);
            }
            SpecOperationIr::Construct => {
                let arguments = self.emit_pre_evaluated_arg_vector(
                    &inputs[1..].iter().collect::<Vec<_>>(),
                    function,
                );
                self.emit_function_or_proxy_construct_with_argv(
                    &inputs[0], &inputs[0], &arguments, &pending, function,
                )?;
                arguments.clear(function);
            }
            SpecOperationIr::WithEnvironmentHasBinding => {
                if operands[1].kind != ValueKind::String {
                    return Err(EmitError::unsupported(
                        "WithEnvironmentHasBinding requires a String binding name",
                    ));
                }
                let name = schema.reserve_gc_local(function).initialize(
                    inputs[1].cast_reference::<StringValue>(schema, function),
                    function,
                );
                schema
                    .call_helper(
                        crate::runtime_helpers::WithEnvironmentHasBindingArguments::new(
                            &inputs[0],
                            &name,
                            self.current_environment(),
                            self.current_program(),
                        ),
                        self.runtime_helper_base()?,
                        function,
                    )
                    .store(&pending, function);
                name.clear(function);
            }
            SpecOperationIr::WithEnvironmentGetBindingValueSloppy
            | SpecOperationIr::WithEnvironmentGetBindingValueStrict => {
                if operands[1].kind != ValueKind::String {
                    return Err(EmitError::unsupported(
                        "With GetBindingValue requires a String binding name",
                    ));
                }
                let name = schema.reserve_gc_local(function).initialize(
                    inputs[1].cast_reference::<StringValue>(schema, function),
                    function,
                );
                let strictness = match operation {
                    SpecOperationIr::WithEnvironmentGetBindingValueSloppy => Strictness::Sloppy,
                    SpecOperationIr::WithEnvironmentGetBindingValueStrict => Strictness::Strict,
                    _ => unreachable!("closed With GetBindingValue group"),
                };
                self.emit_selected_with_get_binding_value(
                    &name, &inputs[0], strictness, &pending, function,
                )?;
                name.clear(function);
            }
            SpecOperationIr::Get
            | SpecOperationIr::GetV
            | SpecOperationIr::GetMethod
            | SpecOperationIr::HasProperty
            | SpecOperationIr::HasOwnProperty
            | SpecOperationIr::DeletePropertyOrThrow
            | SpecOperationIr::Set
            | SpecOperationIr::CreateDataPropertyOrThrow => {
                let lookup = schema.reserve_value_local(function);
                let key_result = schema.reserve_completion(function);
                let property_exit = self.open_frame(ControlFrameKind::Block, function);
                if operation == SpecOperationIr::GetV {
                    let found =
                        self.emit_get_v_static_length(&operands[1], &inputs[0], &pending, function);
                    if let Some(found) = found {
                        found.load(function);
                        schema.release_i32_local(found, function);
                        self.emit_branch_if_to_target(property_exit, function);
                    }
                    // Both operands are saved. Concrete own-data probes neither
                    // coerce a key nor invoke user code, so a hit needs no boxing.
                    // A miss retains the original ToObject -> ToPropertyKey order.
                    if let Some((bits, signedness)) = key_bits.take() {
                        let found = self.emit_int32_array_own_data_read(
                            &inputs[0], bits, signedness, &pending, function,
                        );
                        found.load(function);
                        schema.release_i32_local(found, function);
                        self.emit_branch_if_to_target(property_exit, function);
                        // Every remaining route reads the raw key's Number.
                        bits.load(function);
                        signedness.emit_to_f64(function);
                        function.instruction(&Instruction::I64ReinterpretF64);
                        inputs[1].scalar().store(function);
                        inputs[1].set_number(inputs[1].scalar(), function);
                        schema.release_i32_local(bits, function);
                    } else if operands[1].possible_kinds.contains(ValueKind::Number) {
                        let found = self.emit_raw_numeric_array_own_data_read(
                            &inputs[0], &inputs[1], &pending, function,
                        );
                        found.load(function);
                        schema.release_i32_local(found, function);
                        self.emit_branch_if_to_target(property_exit, function);
                    }
                    if operands[1].possible_kinds.contains(ValueKind::Number) {
                        // A String's own index reads its code unit without
                        // the wrapper ToObject would allocate.
                        if operands[0].possible_kinds.contains(ValueKind::String) {
                            let character = self.emit_raw_numeric_string_index_read(
                                &inputs[0], &inputs[1], &pending, function,
                            );
                            character.load(function);
                            schema.release_i32_local(character, function);
                            self.emit_branch_if_to_target(property_exit, function);
                        }
                    }
                    if operands[1].possible_kinds.contains(ValueKind::String)
                        && operands[0].possible_kinds.contains(ValueKind::Object)
                        && !matches!(&operands[1].expr, ExprIr::String(_))
                    {
                        let general = self.open_frame(ControlFrameKind::Block, function);
                        // For an object base and a String key both conversions are
                        // identities. Share the raw-key read with ordinary computed
                        // member expressions instead of expanding a lookup in P.
                        inputs[0].tag().load(function);
                        function
                            .instruction(&Instruction::I32Const(WasmRuntimeValueTag::Object.tag()));
                        function.instruction(&Instruction::I32Ne);
                        self.emit_branch_if_to_target(general, function);
                        inputs[1].tag().load(function);
                        function
                            .instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                        function.instruction(&Instruction::I32Ne);
                        self.emit_branch_if_to_target(general, function);
                        schema.call_eq_helper_catching(
                            crate::runtime_helpers::DynamicPropertyReadArguments::new(
                                &inputs[0],
                                &inputs[0],
                                &inputs[1],
                                self.current_environment(),
                                self.current_program(),
                            ),
                            &pending,
                            self.runtime_helper_base()?,
                            function,
                        );
                        self.emit_branch_to_target(property_exit, function);
                        self.pop_control(ControlFrameKind::Block);
                        function.instruction(&Instruction::End);
                    }
                }
                // Source operands already completed in order. A static String
                // key needs no observable coercion; the read site's miss
                // kernel owns primitive boxing, nullish errors and getter
                // receiver rules. Only a "length" key, whose String and Array
                // reads precede it, reaches the site here.
                let planned_get_v = match &operands[1].expr {
                    ExprIr::String(name)
                        if operation == SpecOperationIr::GetV
                            && self.plans_static_read(
                                &operands[0],
                                &PropertyKeyIr::StaticString(name.clone()),
                            ) =>
                    {
                        self.emit_planned_property_read(
                            &operands[0],
                            name,
                            &inputs[0],
                            pending.value(),
                            function,
                        )?;
                        // The site propagated its Throw itself.
                        pending.set_normal(pending.value(), function);
                        true
                    }
                    _ => false,
                };
                let key = if !planned_get_v {
                    match operation {
                        SpecOperationIr::GetV | SpecOperationIr::GetMethod => {
                            self.emit_value_to_object_locals(&inputs[0], &pending, function)?;
                            self.emit_spec_operation_abrupt_exit(&pending, property_exit, function);
                            lookup.copy_from(pending.value(), function);
                        }
                        SpecOperationIr::Get
                        | SpecOperationIr::HasProperty
                        | SpecOperationIr::HasOwnProperty
                        | SpecOperationIr::DeletePropertyOrThrow
                        | SpecOperationIr::Set
                        | SpecOperationIr::CreateDataPropertyOrThrow => {
                            let message = match operation {
                            SpecOperationIr::Get => RuntimeErrorMessage::GET_TARGET_IS_NOT_AN_OBJECT,
                            SpecOperationIr::HasProperty | SpecOperationIr::HasOwnProperty => RuntimeErrorMessage::RIGHT_HAND_SIDE_OF_IN_IS_NOT_AN_OBJECT,
                            SpecOperationIr::DeletePropertyOrThrow => RuntimeErrorMessage::DELETEPROPERTYORTHROW_TARGET_IS_NOT_AN_OBJECT,
                            SpecOperationIr::Set => RuntimeErrorMessage::SET_TARGET_IS_NOT_AN_OBJECT,
                            SpecOperationIr::CreateDataPropertyOrThrow => RuntimeErrorMessage::CREATEDATAPROPERTYORTHROW_TARGET_IS_NOT_AN_OBJECT,
                            _ => unreachable!("closed Object target group"),
                        };
                            self.emit_is_heap_object_like_tag_i32(inputs[0].tag(), function);
                            function.instruction(&Instruction::I32Eqz);
                            self.open_frame(ControlFrameKind::If, function);
                            self.emit_throw_runtime_error(
                                NativeErrorKind::TypeError,
                                message,
                                &pending,
                                function,
                            )?;
                            self.emit_branch_to_target(property_exit, function);
                            self.pop_control(ControlFrameKind::If);
                            function.instruction(&Instruction::End);
                            lookup.copy_from(&inputs[0], function);
                        }
                        _ => unreachable!("closed property group"),
                    }
                    if operation == SpecOperationIr::GetV
                        && matches!(&operands[1].expr, ExprIr::String(_))
                    {
                        key_result.set_normal(&inputs[1], function);
                    } else {
                        self.emit_value_to_property_key_completion(
                            &inputs[1],
                            &key_result,
                            function,
                        )?;
                    }
                    key_result.kind().load(function);
                    function
                        .instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
                    function.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, function);
                    pending.copy_from(&key_result, function);
                    self.emit_branch_to_target(property_exit, function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                    let key_value = schema.reserve_value_local(function);
                    key_value.copy_from(key_result.value(), function);
                    let key = PropertyKeyLocals::from_converted_value(key_value);
                    match operation {
                        SpecOperationIr::Get
                        | SpecOperationIr::GetV
                        | SpecOperationIr::GetMethod => {
                            // GetV boxes only the lookup target; getter this remains
                            // the original value, including primitive receivers.
                            self.emit_dynamic_property_read_with_key_locals(
                                &lookup, &inputs[0], &key, &pending, function,
                            )?;
                            self.emit_spec_operation_abrupt_exit(&pending, property_exit, function);
                            if operation == SpecOperationIr::GetMethod {
                                self.compile_nullish_tagged_i32(pending.value().tag(), function)?;
                                self.open_frame(ControlFrameKind::If, function);
                                pending.value().set_undefined(function);
                                pending.set_normal(pending.value(), function);
                                function.instruction(&Instruction::Else);
                                self.emit_is_callable_i32(pending.value(), function)?;
                                function.instruction(&Instruction::I32Eqz);
                                self.open_frame(ControlFrameKind::If, function);
                                self.emit_throw_runtime_error(
                                    NativeErrorKind::TypeError,
                                    RuntimeErrorMessage::GETMETHOD_TARGET_IS_NOT_CALLABLE,
                                    &pending,
                                    function,
                                )?;
                                self.pop_control(ControlFrameKind::If);
                                function.instruction(&Instruction::End);
                                self.pop_control(ControlFrameKind::If);
                                function.instruction(&Instruction::End);
                            }
                        }
                        SpecOperationIr::HasProperty => {
                            schema
                                .call_helper(
                                    crate::runtime_helpers::ObjectHasPropertyArguments::new(
                                        &lookup,
                                        &key,
                                        self.current_environment(),
                                        self.current_program(),
                                    ),
                                    self.runtime_helper_base()?,
                                    function,
                                )
                                .store(&pending, function);
                        }
                        SpecOperationIr::HasOwnProperty => {
                            let descriptor =
                                self.emit_direct_own_descriptor_fact(&lookup, &key, function)?;
                            descriptor.load(schema, function);
                            function.instruction(&Instruction::RefIsNull);
                            function.instruction(&Instruction::I32Eqz);
                            boolean.store(function);
                            pending.value().set_boolean(boolean, function);
                            pending.set_normal(pending.value(), function);
                            descriptor.clear(function);
                        }
                        SpecOperationIr::DeletePropertyOrThrow => {
                            self.emit_object_delete(&lookup, &key, &pending, function)?;
                            self.emit_spec_operation_abrupt_exit(&pending, property_exit, function);
                            self.compile_truthy_tagged_i32(pending.value(), function)?;
                            function.instruction(&Instruction::I32Eqz);
                            self.open_frame(ControlFrameKind::If, function);
                            self.emit_throw_runtime_error(
                                NativeErrorKind::TypeError,
                                RuntimeErrorMessage::CANNOT_DELETE_PROPERTY,
                                &pending,
                                function,
                            )?;
                            self.pop_control(ControlFrameKind::If);
                            function.instruction(&Instruction::End);
                        }
                        SpecOperationIr::Set => {
                            schema
                                .call_helper(
                                    crate::runtime_helpers::OrdinarySetArguments::new(
                                        &lookup,
                                        &inputs[0],
                                        &key,
                                        &inputs[2],
                                        self.current_environment(),
                                        self.current_program(),
                                    ),
                                    self.runtime_helper_base()?,
                                    function,
                                )
                                .store(&pending, function);
                        }
                        SpecOperationIr::CreateDataPropertyOrThrow => {
                            self.emit_create_data_property_or_throw(
                                &lookup, &key, &inputs[2], &pending, function,
                            )?;
                            self.emit_spec_operation_abrupt_exit(&pending, property_exit, function);
                            pending.value().set_undefined(function);
                            pending.set_normal(pending.value(), function);
                        }
                        _ => unreachable!("closed property group"),
                    }
                    Some(key)
                } else {
                    None
                };
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                key_result.clear(function);
                if let Some(key) = key {
                    key.clear(function);
                }
                lookup.clear(function);
            }
            SpecOperationIr::CopyDataProperties => {
                self.emit_is_heap_object_like_tag_i32(inputs[0].tag(), function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_throw_runtime_error(
                    NativeErrorKind::TypeError,
                    RuntimeErrorMessage::CREATEDATAPROPERTYORTHROW_TARGET_IS_NOT_AN_OBJECT,
                    &pending,
                    function,
                )?;
                self.emit_branch_to_target(exit, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.emit_copy_data_properties_into(
                    &inputs[1],
                    &[],
                    &inputs[0],
                    &pending,
                    function,
                )?;
                self.emit_spec_operation_abrupt_exit(&pending, exit, function);
                pending.value().set_undefined(function);
                pending.set_normal(pending.value(), function);
            }
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(scalar, function);
        schema.release_i32_local(boolean, function);
        result.project(self, output, inputs, function);
        Ok(())
    }

    /// GetV with a literal String key through the site's record. The key
    /// operand is a compiler-owned String whose evaluation observes nothing,
    /// so only the base is evaluated; the site's miss kernel owns primitive
    /// boxing, nullish errors and getter receivers. A "length" key keeps
    /// the general path's String and Array length reads.
    fn try_compile_static_get_v(
        &mut self,
        operation: SpecOperationIr,
        operands: &[TypedExpr],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        if operation != SpecOperationIr::GetV {
            return Ok(false);
        }
        let ExprIr::String(name) = &operands[1].expr else {
            return Ok(false);
        };
        let key = PropertyKeyIr::StaticString(name.clone());
        if name == "length" || !self.plans_static_read(&operands[0], &key) {
            return Ok(false);
        }
        let schema = self.runtime_schema();
        let base = schema.reserve_value_local(function);
        self.compile_expr_to_value(&operands[0], &base, function)?;
        self.emit_planned_property_read(&operands[0], name, &base, output, function)?;
        base.clear(function);
        Ok(true)
    }

    fn emit_spec_operation_abrupt_exit(
        &mut self,
        pending: &CompletionLocals,
        exit: crate::emit::ControlTarget,
        function: &mut Function,
    ) {
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    pub(crate) fn emit_to_boolean_payload_from_tagged_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.compile_truthy_tagged_i32(value, function)?;
        function.instruction(&Instruction::I64ExtendI32U);
        Ok(())
    }

    pub(crate) fn emit_is_htmldda_function_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // Only a FunctionObject has the [[IsHTMLDDA]] slot, and only the
        // Function tag can carry one (`javascript_tag`): every other tag is 0
        // without a reference test.
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        self.emit_function_tag_is_htmldda_i32(value, function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// [[IsHTMLDDA]] of a Function-tagged value. Bound functions share that
    /// tag, so the record is tested once; the cast that proves it leaves the
    /// record for its field.
    pub(crate) fn emit_function_tag_is_htmldda_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        function.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EQREF,
        ))));
        let other = function.label_depth();
        let callable = value.sealed_reference_or_fail_to::<FunctionObject>(schema, other, function);
        let _ = schema
            .struct_type::<FunctionObject>()
            .field(FunctionObjectSchema::IS_HTMLDDA)
            .read_top(callable, function);
        function.instruction(&Instruction::Br(1));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Drop);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
    }

    pub(crate) fn compile_truthy_tagged_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        value.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::Else);
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        let string_slot = schema.reserve_gc_local(function);
        let string = string_slot.initialize(
            value.cast_reference::<StringValue>(schema, function),
            function,
        );
        self.emit_string_length_i32(&string, function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Eqz);
        string.clear(function);
        function.instruction(&Instruction::Else);
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        value.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Eq);
        value.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        value.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::Else);
        if self.has_bigint() {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
            function.instruction(&Instruction::I32Eq);
            // Of the types a value can have, BigInt is the unusual one.
            function.unlikely(&Instruction::If(BlockType::Result(ValType::I32)));
            let bigint_slot = schema.reserve_gc_local(function);
            let bigint = bigint_slot.initialize(
                value.cast_reference::<BigIntValue>(schema, function),
                function,
            );
            let limbs_slot = schema.reserve_gc_local(function);
            let limbs = limbs_slot.initialize(
                schema
                    .struct_type::<BigIntValue>()
                    .field(BigIntValueSchema::LIMBS)
                    .read(&bigint, schema, function)
                    .reference(),
                function,
            );
            // Canonical zero has no magnitude limbs; every nonzero value has a
            // nonzero final limb, independently of the sign.
            schema
                .array_type::<BigIntLimbArray>()
                .length(&limbs, schema, function);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::I32Eqz);
            limbs.clear(function);
            bigint.clear(function);
            function.instruction(&Instruction::Else);
        }
        self.compile_nullish_tagged_i32(value.tag(), function)?;
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::Else);
        self.emit_is_htmldda_function_i32(value, function)?;
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::End);
        if self.has_bigint() {
            function.instruction(&Instruction::End);
        }
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_nullish_tagged_i32(
        &self,
        tag: I32Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        tag.load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        tag.load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Null as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32Or);
        Ok(())
    }

    pub(crate) fn emit_tagged_to_primitive_locals(
        &mut self,
        hint: ToPrimitiveHint,
        input: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        route: ToPrimitiveAbruptRoute,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_tagged_to_primitive_locals_pending(hint, input, result, function)?;
        self.finish_to_primitive_operation(route, result, function)
    }

    /// Every caller consumes the registered hint-specific conversion body and
    /// its complete result. The helper receives the original caller Environment.
    pub(crate) fn emit_tagged_to_primitive_locals_pending(
        &mut self,
        hint: ToPrimitiveHint,
        input: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let base = self.runtime_helper_base()?;
        // ToPrimitive returns a primitive input unchanged; only objects reach
        // the helper's @@toPrimitive / OrdinaryToPrimitive body.
        self.emit_is_primitive_tag_i32(input.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(input, function);
        function.instruction(&Instruction::Else);
        schema.call_value_helper_catching(
            crate::runtime_helpers::ValueToPrimitiveArguments::new(
                input,
                crate::gc_types::GcIndex::Constant(
                    crate::runtime_helpers::RuntimeHelperId::to_primitive_hint_code(hint) as u32,
                ),
                self.current_environment(),
                self.current_program(),
            ),
            result,
            base,
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Sole physical GetMethod/OrdinaryToPrimitive body, emitted only by the
    /// registered `ValueToPrimitive` helper compiler (`hint`: 0=default, 1=number, 2=string).
    pub(crate) fn emit_tagged_to_primitive_locals_pending_dynamic(
        &mut self,
        hint: crate::gc_types::I32Local,
        input: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let method = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        method.set_undefined(function);
        pending.initialize(function);
        result.initialize(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        self.emit_is_primitive_tag_i32(input.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(input, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        let symbol_slot = schema.reserve_gc_local(function);
        let symbol = symbol_slot.initialize(
            self.emit_well_known_symbol_reference(
                scriptw_ir::WellKnownSymbol::ToPrimitive,
                function,
            )?,
            function,
        );
        let key = PropertyKeyLocals::from_symbol(schema, &symbol, function);
        symbol.clear(function);
        self.emit_object_read_with_throw_routing(
            input,
            input,
            &key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        key.clear(function);
        self.emit_conversion_abrupt_exit(&pending, result, exit, function);
        method.copy_from(pending.value(), function);
        self.compile_nullish_tagged_i32(method.tag(), function)?;
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_is_callable_i32(&method, function)?;
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_OBJECT_TO_PRIMITIVE_VALUE,
            result,
            function,
        )?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let hint_text = schema
            .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
            .initialize_null(schema, function);
        hint.load(function);
        function.instruction(&Instruction::I32Const(
            crate::runtime_helpers::RuntimeHelperId::to_primitive_hint_code(
                ToPrimitiveHint::Default,
            ),
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        hint_text.replace(
            self.emit_interned_string_reference("default", function)?
                .nullable(),
            function,
        );
        function.instruction(&Instruction::Else);
        hint.load(function);
        function.instruction(&Instruction::I32Const(
            crate::runtime_helpers::RuntimeHelperId::to_primitive_hint_code(
                ToPrimitiveHint::Number,
            ),
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        hint_text.replace(
            self.emit_interned_string_reference("number", function)?
                .nullable(),
            function,
        );
        function.instruction(&Instruction::Else);
        hint_text.replace(
            self.emit_interned_string_reference("string", function)?
                .nullable(),
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let resolved_hint = schema.reserve_gc_local(function).initialize(
            hint_text.load(schema, function).require_non_null(function),
            function,
        );
        hint_text.clear(function);
        let hint_value = schema.reserve_value_local(function);
        hint_value.set_reference(&resolved_hint, schema, function);
        let arguments = self.emit_pre_evaluated_arg_vector(&[&hint_value], function);
        self.emit_function_handle_call_with_argv_inner(
            &method,
            Some(input),
            &arguments,
            &pending,
            PropagateCallThrow::LeaveInCompletion,
            function,
        )?;
        arguments.clear(function);
        hint_value.clear(function);
        resolved_hint.clear(function);
        self.emit_conversion_abrupt_exit(&pending, result, exit, function);
        self.emit_is_primitive_tag_i32(pending.value().tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.copy_from(&pending, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_OBJECT_TO_PRIMITIVE_VALUE,
            result,
            function,
        )?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // OrdinaryToPrimitive: string hint tries ("toString", "valueOf"),
        // default/number hint tries ("valueOf", "toString").
        let step = schema.reserve_i32_local(function);
        step.set_constant(0, function);
        let loop_target = self.open_frame(ControlFrameKind::Loop, function);
        let name_opt = schema
            .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
            .initialize_null(schema, function);
        hint.load(function);
        function.instruction(&Instruction::I32Const(
            crate::runtime_helpers::RuntimeHelperId::to_primitive_hint_code(
                ToPrimitiveHint::String,
            ),
        ));
        function.instruction(&Instruction::I32Eq);
        step.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        name_opt.replace(
            self.emit_interned_string_reference("toString", function)?
                .nullable(),
            function,
        );
        function.instruction(&Instruction::Else);
        name_opt.replace(
            self.emit_interned_string_reference("valueOf", function)?
                .nullable(),
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let name = schema.reserve_gc_local(function).initialize(
            name_opt.load(schema, function).require_non_null(function),
            function,
        );
        name_opt.clear(function);
        let key = PropertyKeyLocals::from_string(schema, &name, function);
        name.clear(function);
        self.emit_object_read_with_throw_routing(
            input,
            input,
            &key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        key.clear(function);
        self.emit_conversion_abrupt_exit(&pending, result, exit, function);
        method.copy_from(pending.value(), function);
        self.emit_is_callable_i32(&method, function)?;
        self.open_frame(ControlFrameKind::If, function);
        let arguments = self.emit_pre_evaluated_arg_vector(&[], function);
        self.emit_function_handle_call_with_argv_inner(
            &method,
            Some(input),
            &arguments,
            &pending,
            PropagateCallThrow::LeaveInCompletion,
            function,
        )?;
        arguments.clear(function);
        self.emit_conversion_abrupt_exit(&pending, result, exit, function);
        self.emit_is_primitive_tag_i32(pending.value().tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.copy_from(&pending, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        step.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        step.store(function);
        step.load(function);
        function.instruction(&Instruction::I32Const(2));
        function.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(loop_target, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        schema.release_i32_local(step, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_OBJECT_TO_PRIMITIVE_VALUE,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        pending.clear(function);
        method.clear(function);
        Ok(())
    }

    /// OrdinaryToPrimitive deliberately skips the @@toPrimitive lookup. Its
    /// Date and generic ToPrimitive consumers share the same Get/Call order
    /// and retain the complete abrupt result.
    pub(crate) fn emit_ordinary_to_primitive_pending(
        &mut self,
        hint: ToPrimitiveHint,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let method = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        method.set_undefined(function);
        pending.initialize(function);
        result.initialize(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        let names = match hint {
            ToPrimitiveHint::String => ["toString", "valueOf"],
            ToPrimitiveHint::Default | ToPrimitiveHint::Number => ["valueOf", "toString"],
        };
        for name in names {
            let name_slot = schema.reserve_gc_local(function);
            let name = name_slot.initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
            let key = PropertyKeyLocals::from_string(schema, &name, function);
            name.clear(function);
            self.emit_object_read_with_throw_routing(
                input,
                input,
                &key,
                &pending,
                AccessorThrowRouting::LeaveInCompletion,
                function,
            )?;
            key.clear(function);
            self.emit_conversion_abrupt_exit(&pending, result, exit, function);
            method.copy_from(pending.value(), function);
            self.emit_is_callable_i32(&method, function)?;
            self.open_frame(ControlFrameKind::If, function);
            let arguments = self.emit_pre_evaluated_arg_vector(&[], function);
            self.emit_function_handle_call_with_argv_inner(
                &method,
                Some(input),
                &arguments,
                &pending,
                PropagateCallThrow::LeaveInCompletion,
                function,
            )?;
            arguments.clear(function);
            self.emit_conversion_abrupt_exit(&pending, result, exit, function);
            self.emit_is_primitive_tag_i32(pending.value().tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            result.copy_from(&pending, function);
            self.emit_branch_to_target(exit, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_OBJECT_TO_PRIMITIVE_VALUE,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        pending.clear(function);
        method.clear(function);
        Ok(())
    }

    fn emit_conversion_abrupt_exit(
        &mut self,
        pending: &crate::gc_types::CompletionLocals,
        result: &crate::gc_types::CompletionLocals,
        exit: crate::emit::ControlTarget,
        function: &mut Function,
    ) {
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.copy_from(pending, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    pub(crate) fn emit_tagged_to_primitive_locals_in_current_function_realm(
        &mut self,
        hint: ToPrimitiveHint,
        input: &ValueLocals,
        function: &mut Function,
    ) -> Result<CurrentFunctionRealmPrimitiveLocals, EmitError> {
        let schema = self.runtime_schema();
        let result = schema.reserve_completion(function);
        self.emit_tagged_to_primitive_locals(
            hint,
            input,
            &result,
            ToPrimitiveAbruptRoute::ReturnCurrentFunction,
            function,
        )?;
        let value = schema.reserve_value_local(function);
        value.copy_from(result.value(), function);
        result.clear(function);
        Ok(CurrentFunctionRealmPrimitiveLocals { value })
    }

    pub(crate) fn emit_current_function_realm_primitive_to_tagged_locals(
        &mut self,
        primitive: CurrentFunctionRealmPrimitiveLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        output.copy_from(&primitive.value, function);
        primitive.value.clear(function);
    }

    pub(crate) fn emit_is_primitive_tag_i32(&self, tag: I32Local, function: &mut Function) {
        crate::gc_types::emit_tag_in(tag, crate::gc_types::PRIMITIVE_TAGS, function);
    }

    pub(crate) fn emit_is_bigint_tag_i32(&self, tag: I32Local, function: &mut Function) {
        if !self.has_bigint() {
            function.instruction(&Instruction::I32Const(0));
            return;
        }
        tag.load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
        function.instruction(&Instruction::I32Eq);
    }

    pub(crate) fn emit_is_heap_object_like_tag_i32(&self, tag: I32Local, function: &mut Function) {
        crate::gc_types::emit_tag_in(tag, crate::gc_types::OBJECT_TAGS, function);
    }

    fn emit_numeric_bigint_operation(
        &mut self,
        operation: BigIntHelperOp,
        left: &ValueLocals,
        right: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            function.instruction(&Instruction::Unreachable);
            return Ok(());
        }
        let schema = self.runtime_schema();
        let selector = schema.reserve_i32_local(function);
        let result = schema.reserve_completion(function);
        function.instruction(&Instruction::I32Const(operation.runtime_code() as i32));
        selector.store(function);
        schema
            .call_helper(
                crate::runtime_helpers::BigIntArithmeticArguments::new(left, right, selector),
                self.runtime_helper_base()?,
                function,
            )
            .store(&result, function);
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &result,
            function,
        )?;
        output.copy_from(result.value(), function);
        result.clear(function);
        schema.release_i32_local(selector, function);
        Ok(())
    }

    fn emit_numeric_pair_agreement(
        &mut self,
        left: &ValueLocals,
        right: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            return Ok(());
        }
        self.emit_is_bigint_tag_i32(left.tag(), function);
        self.emit_is_bigint_tag_i32(right.tag(), function);
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        function.rarely_reached();
        let error = self.runtime_schema().reserve_completion(function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_MIX_BIGINT_AND_OTHER_TYPES,
            &error,
            function,
        )?;
        self.completion().copy_from(&error, function);
        error.clear(function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn compile_numeric_operand_pair(
        &mut self,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        left: &ValueLocals,
        right: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let pending = self.runtime_schema().reserve_completion(function);
        self.compile_expr_to_value(lhs, left, function)?;
        self.compile_expr_to_value(rhs, right, function)?;
        for (value, operand) in [(left, lhs), (right, rhs)] {
            // ToNumeric of a Number literal is the literal.
            if matches!(&operand.expr, ExprIr::Number(_)) {
                continue;
            }
            self.emit_value_to_numeric_locals(value, &pending, function)?;
            self.finish_to_primitive_operation(
                ToPrimitiveAbruptRoute::ActiveHandler,
                &pending,
                function,
            )?;
            value.copy_from(pending.value(), function);
        }
        pending.clear(function);
        self.emit_numeric_pair_agreement(left, right, function)
    }

    /// Coerce a dynamic operand paired with a statically known Number operand:
    /// fast-paths `dynamic.tag == Number` directly, and moves `ToNumeric` plus
    /// the mixed-Number/BigInt `TypeError` check onto the cold fallback arm.
    fn emit_coerce_dynamic_partner_to_number(
        &mut self,
        dynamic: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        dynamic.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        function.rarely_reached();
        let pending = schema.reserve_completion(function);
        self.emit_value_to_numeric_locals(dynamic, &pending, function)?;
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &pending,
            function,
        )?;
        dynamic.copy_from(pending.value(), function);
        pending.clear(function);
        if self.has_bigint() {
            self.emit_is_bigint_tag_i32(dynamic.tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            function.rarely_reached();
            let error = schema.reserve_completion(function);
            self.emit_throw_runtime_error(
                NativeErrorKind::TypeError,
                RuntimeErrorMessage::CANNOT_MIX_BIGINT_AND_OTHER_TYPES,
                &error,
                function,
            )?;
            self.completion().copy_from(&error, function);
            error.clear(function);
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_coercive_binary_number_to_locals(
        &mut self,
        op: ArithmeticBinaryOp,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if matches!(op, ArithmeticBinaryOp::Mod)
            && self.try_compile_bounded_remainder(lhs, rhs, output.scalar(), function)?
        {
            output.set_number(output.scalar(), function);
            return Ok(());
        }
        if lhs.kind == ValueKind::Number && rhs.kind == ValueKind::Number {
            return self.compile_binary_number_to_value(op, lhs, rhs, output, function);
        }
        if matches!(op, ArithmeticBinaryOp::Add) {
            return self.compile_coercive_add_to_locals(lhs, rhs, output, function);
        }
        if lhs.kind == ValueKind::Number || rhs.kind == ValueKind::Number {
            let schema = self.runtime_schema();
            let known_bits = schema.reserve_i64_local(function);
            let dynamic = schema.reserve_value_local(function);
            if lhs.kind == ValueKind::Number {
                self.compile_number_payload(lhs, known_bits, function)?;
                self.compile_expr_to_value(rhs, &dynamic, function)?;
                self.emit_coerce_dynamic_partner_to_number(&dynamic, function)?;
                self.emit_number_arithmetic(
                    op,
                    known_bits,
                    dynamic.scalar(),
                    output.scalar(),
                    function,
                )?;
            } else {
                self.compile_expr_to_value(lhs, &dynamic, function)?;
                self.compile_number_payload(rhs, known_bits, function)?;
                self.emit_coerce_dynamic_partner_to_number(&dynamic, function)?;
                self.emit_number_arithmetic(
                    op,
                    dynamic.scalar(),
                    known_bits,
                    output.scalar(),
                    function,
                )?;
            }
            output.set_number(output.scalar(), function);
            dynamic.clear(function);
            schema.release_i64_local(known_bits, function);
            return Ok(());
        }
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        self.compile_numeric_operand_pair(lhs, rhs, &left, &right, function)?;
        if self.has_bigint() {
            self.emit_is_bigint_tag_i32(left.tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            function.rarely_reached();
            self.emit_numeric_bigint_operation(
                BigIntHelperOp::from_arithmetic(op),
                &left,
                &right,
                output,
                function,
            )?;
            function.instruction(&Instruction::Else);
            self.emit_number_arithmetic(
                op,
                left.scalar(),
                right.scalar(),
                output.scalar(),
                function,
            )?;
            output.set_number(output.scalar(), function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        } else {
            self.emit_number_arithmetic(
                op,
                left.scalar(),
                right.scalar(),
                output.scalar(),
                function,
            )?;
            output.set_number(output.scalar(), function);
        }
        right.clear(function);
        left.clear(function);
        Ok(())
    }

    pub(crate) fn compile_binary_number_to_value(
        &mut self,
        op: ArithmeticBinaryOp,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.compile_number_arithmetic_payload(op, lhs, rhs, output.scalar(), function)?;
        output.set_number(output.scalar(), function);
        Ok(())
    }

    fn emit_number_arithmetic(
        &mut self,
        op: ArithmeticBinaryOp,
        left: crate::gc_types::I64Local,
        right: crate::gc_types::I64Local,
        output: crate::gc_types::I64Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match op {
            ArithmeticBinaryOp::Mod => {
                self.emit_number_remainder_payload(left, right, output, function)
            }
            ArithmeticBinaryOp::Exp => {
                self.emit_number_pow_payload(left, right, output, function)?
            }
            ArithmeticBinaryOp::Add
            | ArithmeticBinaryOp::Sub
            | ArithmeticBinaryOp::Mul
            | ArithmeticBinaryOp::Div => {
                left.load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                right.load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                match op {
                    ArithmeticBinaryOp::Add => function.instruction(&Instruction::F64Add),
                    ArithmeticBinaryOp::Sub => function.instruction(&Instruction::F64Sub),
                    ArithmeticBinaryOp::Mul => function.instruction(&Instruction::F64Mul),
                    ArithmeticBinaryOp::Div => function.instruction(&Instruction::F64Div),
                    ArithmeticBinaryOp::Mod | ArithmeticBinaryOp::Exp => {
                        unreachable!("handled by exact numeric owner")
                    }
                };
                function.instruction(&Instruction::I64ReinterpretF64);
                output.store(function);
            }
        }
        Ok(())
    }

    pub(crate) fn compile_bitwise_numeric_to_locals(
        &mut self,
        op: BitwiseBinaryOp,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // A Number operand, or `>>>`, excludes a BigInt result: the int32
        // owner evaluates it and this Number consumer converts its bits once.
        if let Some(value) = Int32Expression::binary(op, lhs, rhs) {
            self.compile_int32_number_payload(&value, output.scalar(), function)?;
            output.set_number(output.scalar(), function);
            return Ok(());
        }
        let bigint_op = op
            .bigint_op()
            .expect("int32 admission owns every unsigned right shift");
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        // Neither operand is a Number, so neither is a literal either.
        self.compile_numeric_operand_pair(lhs, rhs, &left, &right, function)?;
        if self.has_bigint() {
            self.emit_is_bigint_tag_i32(left.tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            function.rarely_reached();
            self.emit_numeric_bigint_operation(
                BigIntHelperOp::from_bitwise(bigint_op),
                &left,
                &right,
                output,
                function,
            )?;
            function.instruction(&Instruction::Else);
            self.emit_number_bitwise_to_locals(
                op,
                BitwiseOperand::Payload(left.scalar()),
                BitwiseOperand::Payload(right.scalar()),
                output,
                function,
            );
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        } else {
            self.emit_number_bitwise_to_locals(
                op,
                BitwiseOperand::Payload(left.scalar()),
                BitwiseOperand::Payload(right.scalar()),
                output,
                function,
            );
        }
        right.clear(function);
        left.clear(function);
        Ok(())
    }

    fn emit_number_bitwise_to_locals(
        &mut self,
        op: BitwiseBinaryOp,
        left: BitwiseOperand,
        right: BitwiseOperand,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        emit_number_bitwise_operands(
            self.runtime_schema(),
            op,
            left,
            right,
            output.scalar(),
            function,
        );
        output.set_number(output.scalar(), function);
    }

    pub(crate) fn emit_to_integer_or_infinity_number_payload_from_number_payload(
        &self,
        number_payload_local: crate::gc_types::I64Local,
        out_payload_local: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::I64ReinterpretF64);
        out_payload_local.store(function);
        function.instruction(&Instruction::Else);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::I64ReinterpretF64);
        out_payload_local.store(function);
        function.instruction(&Instruction::Else);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        function.instruction(&Instruction::F64Eq);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::NEG_INFINITY)));
        function.instruction(&Instruction::F64Eq);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        number_payload_local.load(function);
        out_payload_local.store(function);
        function.instruction(&Instruction::Else);
        // trunc of a finite nonzero value without a rounding operator: below
        // 2^63 in magnitude the saturating i64 truncation converted back,
        // otherwise the value itself, already integral. Adding +0 gives -0's
        // and a negative fraction's truncation the same +0 either way.
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncSatF64S);
        function.instruction(&Instruction::F64ConvertI64S);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number_payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Abs);
        function.instruction(&Instruction::F64Const(Ieee64::from(
            9_223_372_036_854_775_808.0,
        )));
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::Select);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Add);
        function.instruction(&Instruction::I64ReinterpretF64);
        out_payload_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
    }

    pub(crate) fn emit_value_to_numeric_locals(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            return self.emit_value_to_number_payload(input, result, function);
        }
        let schema = self.runtime_schema();
        if self.outline_value_to_numeric {
            // ToNumeric of a Number is the Number itself.
            input.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            result.set_normal(input, function);
            function.instruction(&Instruction::Else);
            function.rarely_reached();
            schema.call_value_helper_catching(
                crate::runtime_helpers::ValueToNumericArguments::new(
                    input,
                    self.current_environment(),
                    self.current_program(),
                ),
                result,
                self.runtime_helper_base()?,
                function,
            );
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            return Ok(());
        }
        let primitive = schema.reserve_completion(function);
        self.emit_tagged_to_primitive_locals_pending(
            ToPrimitiveHint::Number,
            input,
            &primitive,
            function,
        )?;
        result.copy_from(&primitive, function);
        primitive.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        primitive.value().tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_primitive_to_number_completion(primitive.value(), result, false, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        primitive.clear(function);
        Ok(())
    }

    fn emit_bigint_unit_value(
        &self,
        negative: bool,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let length = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let sign = schema.reserve_i32_local(function);
        let limb = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I32Const(1));
        length.store(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        function.instruction(&Instruction::I32Const(i32::from(negative)));
        sign.store(function);
        function.instruction(&Instruction::I64Const(1));
        limb.store(function);
        let construction = crate::gc_types::BigIntConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            length,
            function,
        );
        construction.write(index, limb, schema, function);
        let bigint = schema
            .reserve_gc_local(function)
            .initialize(construction.publish(sign, schema, function), function);
        output.set_reference(&bigint, schema, function);
        bigint.clear(function);
        schema.release_i64_local(limb, function);
        schema.release_i32_local(sign, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(length, function);
    }

    pub(crate) fn emit_numeric_update_to_locals(
        &mut self,
        op: NumericUpdateOp,
        value_kind: NumericUpdateValueKind,
        old: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // ToNumeric already completed. The closed IR kind is the authority for
        // static admission; only Dynamic needs to inspect the runtime tag.
        match value_kind {
            NumericUpdateValueKind::Number => {
                self.emit_number_update_from_numeric(op, old, output, function);
            }
            NumericUpdateValueKind::BigInt => {
                self.emit_bigint_update_from_numeric(op, old, output, function)?;
            }
            NumericUpdateValueKind::Dynamic => {
                if self.has_bigint() {
                    self.emit_is_bigint_tag_i32(old.tag(), function);
                    self.open_frame(ControlFrameKind::If, function);
                    self.emit_bigint_update_from_numeric(op, old, output, function)?;
                    function.instruction(&Instruction::Else);
                    self.emit_number_update_from_numeric(op, old, output, function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                } else {
                    self.emit_number_update_from_numeric(op, old, output, function);
                }
            }
        }
        Ok(())
    }

    fn emit_bigint_update_from_numeric(
        &mut self,
        op: NumericUpdateOp,
        old: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let unit = schema.reserve_value_local(function);
        self.emit_bigint_unit_value(false, &unit, function);
        self.emit_numeric_bigint_operation(
            match op {
                NumericUpdateOp::Increment => BigIntHelperOp::Add,
                NumericUpdateOp::Decrement => BigIntHelperOp::Sub,
            },
            old,
            &unit,
            output,
            function,
        )?;
        unit.clear(function);
        Ok(())
    }

    fn emit_number_update_from_numeric(
        &mut self,
        op: NumericUpdateOp,
        old: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        old.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(1.0)));
        match op {
            NumericUpdateOp::Increment => function.instruction(&Instruction::F64Add),
            NumericUpdateOp::Decrement => function.instruction(&Instruction::F64Sub),
        };
        function.instruction(&Instruction::I64ReinterpretF64);
        output.scalar().store(function);
        output.set_number(output.scalar(), function);
    }

    pub(crate) fn compile_unary_minus_numeric_to_locals(
        &mut self,
        expr: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if expr.kind == ValueKind::Number {
            self.compile_number_payload(expr, output.scalar(), function)?;
            output.scalar().load(function);
            function.instruction(&Instruction::F64ReinterpretI64);
            function.instruction(&Instruction::F64Neg);
            function.instruction(&Instruction::I64ReinterpretF64);
            output.scalar().store(function);
            output.set_number(output.scalar(), function);
            return Ok(());
        }
        let value = schema.reserve_value_local(function);
        self.compile_expr_to_value(expr, &value, function)?;
        let pending = schema.reserve_completion(function);
        self.emit_value_to_numeric_locals(&value, &pending, function)?;
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &pending,
            function,
        )?;
        value.copy_from(pending.value(), function);
        if self.has_bigint() {
            self.emit_is_bigint_tag_i32(value.tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_numeric_bigint_operation(
                BigIntHelperOp::Negate,
                &value,
                &value,
                output,
                function,
            )?;
            function.instruction(&Instruction::Else);
        }
        value.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Neg);
        function.instruction(&Instruction::I64ReinterpretF64);
        output.scalar().store(function);
        output.set_number(output.scalar(), function);
        if self.has_bigint() {
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        pending.clear(function);
        value.clear(function);
        Ok(())
    }

    pub(crate) fn compile_unary_bitwise_numeric_to_locals(
        &mut self,
        op: UnaryBitwiseOp,
        expr: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if expr.kind == ValueKind::Number {
            let value = match op {
                UnaryBitwiseOp::Complement => Int32Expression::of_complement(expr),
            };
            self.compile_int32_number_payload(&value, output.scalar(), function)?;
            output.set_number(output.scalar(), function);
            return Ok(());
        }
        let value = schema.reserve_value_local(function);
        self.compile_expr_to_value(expr, &value, function)?;
        let pending = schema.reserve_completion(function);
        self.emit_value_to_numeric_locals(&value, &pending, function)?;
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &pending,
            function,
        )?;
        value.copy_from(pending.value(), function);
        match op {
            UnaryBitwiseOp::Complement => {
                if self.has_bigint() {
                    self.emit_is_bigint_tag_i32(value.tag(), function);
                    self.open_frame(ControlFrameKind::If, function);
                    let negative_one = schema.reserve_value_local(function);
                    self.emit_bigint_unit_value(true, &negative_one, function);
                    self.emit_numeric_bigint_operation(
                        BigIntHelperOp::BitXor,
                        &value,
                        &negative_one,
                        output,
                        function,
                    )?;
                    negative_one.clear(function);
                    function.instruction(&Instruction::Else);
                    self.emit_number_bitwise_complement(value.scalar(), output, function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                } else {
                    self.emit_number_bitwise_complement(value.scalar(), output, function);
                }
            }
        }
        pending.clear(function);
        value.clear(function);
        Ok(())
    }

    fn emit_number_bitwise_complement(
        &mut self,
        value: crate::gc_types::I64Local,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let bits = schema.reserve_i64_local(function);
        self.emit_to_uint32_i64_from_number_payload(value, bits, function);
        bits.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::I32Xor);
        function.instruction(&Instruction::F64ConvertI32S);
        function.instruction(&Instruction::I64ReinterpretF64);
        output.scalar().store(function);
        output.set_number(output.scalar(), function);
        schema.release_i64_local(bits, function);
    }

    pub(crate) fn emit_to_uint32_i64_from_number_payload(
        &mut self,
        number_payload_local: crate::gc_types::I64Local,
        out_local: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        emit_number_to_uint32_payload(number_payload_local, out_local, function);
    }

    /// Emits ECMA-262 ToUint16 steps 2-5 for a Number payload.
    ///
    /// ToUint16 is exactly the low half of ToUint32. Routing through the
    /// binary64 modulo authority above is important for magnitudes outside
    /// `i64`: truncating to an integer first would saturate and lose the low
    /// bits that String.fromCharCode and the integer conversion require.
    pub(crate) fn emit_to_uint16_i64_from_number_payload(
        &mut self,
        number_payload_local: crate::gc_types::I64Local,
        out_local: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        self.emit_to_uint32_i64_from_number_payload(number_payload_local, out_local, function);
        out_local.load(function);
        function.instruction(&Instruction::I64Const(0xffff));
        function.instruction(&Instruction::I64And);
        out_local.store(function);
    }

    pub(crate) fn emit_nan_payload(&self, function: &mut Function) {
        function.instruction(&Instruction::I64Const(f64::NAN.to_bits() as i64));
    }

    pub(crate) fn emit_number_pow_payload(
        &mut self,
        base: crate::gc_types::I64Local,
        exponent: crate::gc_types::I64Local,
        output: crate::gc_types::I64Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let function_index = self
            .functions
            .number_pow_import_function_index()
            .ok_or_else(|| EmitError::unsupported("missing planned binary64 pow import"))?;
        base.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        exponent.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::Call(function_index));
        function.instruction(&Instruction::I64ReinterpretF64);
        output.store(function);
        Ok(())
    }

    /// Apply `ToLength` with the ordinary callers' existing completion policy.
    /// The numeric output exists only on Normal; the native consumer owns any
    /// rejection, IteratorClose or active-handler continuation of the Throw.
    pub(crate) fn emit_to_length_i64_from_value_locals(
        &mut self,
        input: &ValueLocals,
        output: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_to_number_payload(input, result, function)?;
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_to_length_i64_from_number_payload_local(
            result.value().scalar(),
            output,
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_to_length_i64_from_number_payload_local(
        &self,
        number: I64Local,
        output: I64Local,
        function: &mut Function,
    ) {
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Le);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(0));
        output.store(function);
        function.instruction(&Instruction::Else);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(
            MAX_SAFE_INTEGER as f64,
        )));
        function.instruction(&Instruction::F64Gt);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(MAX_SAFE_INTEGER as i64));
        output.store(function);
        function.instruction(&Instruction::Else);
        // The conversion itself truncates toward zero.
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncF64U);
        output.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
    }

    pub(crate) fn emit_to_index_i64_from_value_locals(
        &mut self,
        input: &ValueLocals,
        output: I64Local,
        error_message: RuntimeErrorMessage,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_to_number_payload(input, result, function)?;
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_to_index_from_number_payload(
            result.value().scalar(),
            output,
            error_message,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_to_index_from_number_payload(
        &mut self,
        number: I64Local,
        output: I64Local,
        error_message: RuntimeErrorMessage,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let integer = schema.reserve_i64_local(function);
        self.emit_to_integer_or_infinity_number_payload_from_number_payload(
            number, integer, function,
        );
        integer.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Lt);
        integer.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(
            MAX_SAFE_INTEGER as f64,
        )));
        function.instruction(&Instruction::F64Gt);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::RangeError,
            error_message,
            result,
            function,
        )?;
        function.instruction(&Instruction::Else);
        integer.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncF64U);
        output.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i64_local(integer, function);
        Ok(())
    }

    pub(crate) fn emit_value_to_number_payload(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.outline_value_to_number {
            // ToNumber of a Number is the Number; of undefined, NaN.
            input.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            result.set_normal(input, function);
            function.instruction(&Instruction::Else);
            input.tag().load(function);
            function.instruction(&Instruction::I32Const(
                WasmRuntimeValueTag::Undefined as i32,
            ));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            let bits = schema.reserve_i64_local(function);
            self.emit_nan_payload(function);
            bits.store(function);
            result.value().set_number(bits, function);
            result.set_normal(result.value(), function);
            schema.release_i64_local(bits, function);
            function.instruction(&Instruction::Else);
            function.rarely_reached();
            schema.call_value_helper_catching(
                crate::runtime_helpers::ValueToNumberArguments::new(
                    input,
                    self.current_environment(),
                    self.current_program(),
                ),
                result,
                self.runtime_helper_base()?,
                function,
            );
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            return Ok(());
        }
        self.emit_value_to_number_composite(input, result, false, function)
    }

    pub(crate) fn emit_value_to_number_payload_allow_bigint(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_to_number_composite(input, result, true, function)
    }

    fn emit_value_to_number_composite(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        allow_bigint: bool,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let primitive = schema.reserve_completion(function);
        self.emit_tagged_to_primitive_locals_pending(
            ToPrimitiveHint::Number,
            input,
            &primitive,
            function,
        )?;
        result.copy_from(&primitive, function);
        primitive.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_primitive_to_number_completion(
            primitive.value(),
            result,
            allow_bigint,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        primitive.clear(function);
        Ok(())
    }

    fn emit_primitive_to_number_completion(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        allow_bigint: bool,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        let bits = schema.reserve_i64_local(function);
        value.copy_from(input, function);
        result.initialize(function);
        self.emit_nan_payload(function);
        bits.store(function);
        for tag in [
            WasmRuntimeValueTag::Number,
            WasmRuntimeValueTag::Null,
            WasmRuntimeValueTag::Boolean,
            WasmRuntimeValueTag::String,
        ] {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(tag as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            match tag {
                WasmRuntimeValueTag::Number => {
                    value.scalar().load(function);
                    bits.store(function);
                }
                WasmRuntimeValueTag::Null => {
                    function.instruction(&Instruction::I64Const(0));
                    bits.store(function);
                }
                WasmRuntimeValueTag::Boolean => {
                    value.scalar().load(function);
                    function.instruction(&Instruction::F64ConvertI64U);
                    function.instruction(&Instruction::I64ReinterpretF64);
                    bits.store(function);
                }
                WasmRuntimeValueTag::String => {
                    let string = schema.reserve_gc_local(function).initialize(
                        value.cast_reference::<StringValue>(schema, function),
                        function,
                    );
                    self.emit_string_to_number_payload(&string, bits, function)?;
                    string.clear(function);
                }
                _ => unreachable!("the primitive numeric conversion loop is closed"),
            }
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        if self.has_bigint() {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            // Of the types a value can have, BigInt is the unusual one.
            function.rarely_reached();
            if allow_bigint {
                let bigint = schema.reserve_gc_local(function).initialize(
                    value.cast_reference::<BigIntValue>(schema, function),
                    function,
                );
                let string = schema.reserve_gc_local(function).initialize(
                    self.emit_bigint_value_to_string_payload(&bigint, function)?,
                    function,
                );
                self.emit_string_to_number_payload(&string, bits, function)?;
                string.clear(function);
                bigint.clear(function);
            } else {
                self.emit_throw_runtime_error(
                    NativeErrorKind::TypeError,
                    RuntimeErrorMessage::CANNOT_CONVERT_BIGINT_TO_NUMBER,
                    result,
                    function,
                )?;
            }
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_SYMBOL_TO_NUMBER,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.value().set_number(bits, function);
        result.set_normal(result.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i64_local(bits, function);
        value.clear(function);
        Ok(())
    }

    /// Convert once and route errors to the active handler before minting the key.
    pub(crate) fn emit_value_to_property_key_locals(
        &mut self,
        input: &ValueLocals,
        function: &mut Function,
    ) -> Result<PropertyKeyLocals, EmitError> {
        let schema = self.runtime_schema();
        let result = schema.reserve_completion(function);
        self.emit_value_to_property_key_completion(input, &result, function)?;
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &result,
            function,
        )?;
        let key = schema.reserve_value_local(function);
        key.copy_from(result.value(), function);
        result.clear(function);
        Ok(PropertyKeyLocals::from_converted_value(key))
    }

    /// Keep the complete conversion result for a caller-owned exit. Only the
    /// normal String/Symbol path can mint a key; no second conversion is needed.
    pub(crate) fn emit_value_to_property_key_locals_or_branch(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        exit: crate::emit::ControlTarget,
        function: &mut Function,
    ) -> Result<PropertyKeyLocals, EmitError> {
        self.emit_value_to_property_key_completion(input, result, function)?;
        self.emit_spec_operation_abrupt_exit(result, exit, function);
        let key = self.runtime_schema().reserve_value_local(function);
        key.copy_from(result.value(), function);
        Ok(PropertyKeyLocals::from_converted_value(key))
    }

    pub(crate) fn emit_value_to_property_key_completion(
        &mut self,
        input: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // A String or Symbol is already its own property key.
        self.emit_is_property_key_i32(input.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(input, function);
        function.instruction(&Instruction::Else);
        self.runtime_schema().call_value_helper_catching(
            crate::runtime_helpers::ValueToPropertyKeyArguments::new(
                input,
                self.current_environment(),
                self.current_program(),
            ),
            result,
            self.runtime_helper_base()?,
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// The registered PropertyKey body alone owns the original fast path and
    /// conversion sequence. Its ToPrimitive phase uses the shared String hint.
    pub(crate) fn emit_value_to_property_key_completion_inner(
        &mut self,
        input: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        self.emit_is_property_key_i32(input.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(input, function);
        function.instruction(&Instruction::Else);
        input.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        // A Number is primitive and its ToString is Number::toString.
        let text = schema.reserve_gc_local(function).initialize(
            self.emit_number_to_string_payload(input.scalar(), function)?,
            function,
        );
        result.value().set_reference(&text, schema, function);
        result.set_normal(result.value(), function);
        text.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_tagged_to_primitive_locals_pending(
            ToPrimitiveHint::String,
            input,
            result,
            function,
        )?;
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.value().tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol as i32));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        let primitive = schema.reserve_value_local(function);
        primitive.copy_from(result.value(), function);
        let base = self
            .runtime_helper_base
            .ok_or_else(|| EmitError::unsupported("missing registered ValueToString helper"))?;
        schema.call_value_helper_catching(
            crate::runtime_helpers::ValueToStringArguments::new(
                &primitive,
                self.current_environment(),
                self.current_program(),
            ),
            result,
            base,
            function,
        );
        primitive.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_is_property_key_i32(&self, tag: I32Local, function: &mut Function) {
        tag.load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        tag.load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32Or);
    }

    pub(crate) fn emit_value_to_bigint_locals(
        &mut self,
        input: &ValueLocals,
        number_policy: BigIntNumberPolicy,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            function.instruction(&Instruction::Unreachable);
            return Ok(());
        }
        let schema = self.runtime_schema();
        let primitive = schema.reserve_completion(function);
        self.emit_tagged_to_primitive_locals_pending(
            ToPrimitiveHint::Number,
            input,
            &primitive,
            function,
        )?;
        result.copy_from(&primitive, function);
        primitive.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_primitive_to_bigint_locals(primitive.value(), number_policy, result, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        primitive.clear(function);
        Ok(())
    }

    fn emit_primitive_to_bigint_locals(
        &mut self,
        input: &ValueLocals,
        number_policy: BigIntNumberPolicy,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        result.initialize(function);
        input.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        // Of the types a value can have, BigInt is the unusual one.
        function.rarely_reached();
        result.set_normal(input, function);
        function.instruction(&Instruction::Else);
        input.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let length = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let negative = schema.reserve_i32_local(function);
        let limb = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I32Const(1));
        length.store(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        function.instruction(&Instruction::I32Const(0));
        negative.store(function);
        input.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I64ExtendI32U);
        limb.store(function);
        let buffer = crate::gc_types::BigIntConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            length,
            function,
        );
        buffer.write(index, limb, schema, function);
        let value = schema
            .reserve_gc_local(function)
            .initialize(buffer.publish(negative, schema, function), function);
        result.value().set_reference(&value, schema, function);
        result.set_normal(result.value(), function);
        value.clear(function);
        schema.release_i64_local(limb, function);
        schema.release_i32_local(negative, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(length, function);
        function.instruction(&Instruction::Else);
        input.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        match number_policy {
            BigIntNumberPolicy::NumberToBigInt => {
                self.emit_number_to_bigint_locals(input.scalar(), result, function)?
            }
            BigIntNumberPolicy::RejectNumber => self.emit_throw_runtime_error(
                NativeErrorKind::TypeError,
                RuntimeErrorMessage::CANNOT_CONVERT_NUMBER_TO_BIGINT,
                result,
                function,
            )?,
        }
        function.instruction(&Instruction::Else);
        input.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let string = schema.reserve_gc_local(function).initialize(
            input.cast_reference::<StringValue>(schema, function),
            function,
        );
        let parsed = schema.reserve_value_local(function);
        let valid = schema.reserve_i32_local(function);
        self.emit_string_to_bigint_locals(&string, &parsed, valid, function)?;
        valid.load(function);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(&parsed, function);
        function.instruction(&Instruction::Else);
        self.emit_throw_runtime_error(
            NativeErrorKind::SyntaxError,
            RuntimeErrorMessage::CANNOT_CONVERT_VALUE_TO_BIGINT,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i32_local(valid, function);
        parsed.clear(function);
        string.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_VALUE_TO_BIGINT,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// StringToBigInt has a nonthrowing failure result, consumed by ToBigInt,
    /// equality and relational comparison with their distinct continuations.
    pub(crate) fn emit_string_to_bigint_locals(
        &mut self,
        string: &GcLocal<StringValue>,
        output: &ValueLocals,
        valid: I32Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            function.instruction(&Instruction::Unreachable);
            return Ok(());
        }
        let schema = self.runtime_schema();
        output.set_undefined(function);
        let start = schema.reserve_i64_local(function);
        let end = schema.reserve_i64_local(function);
        let cursor = schema.reserve_i64_local(function);
        let unit = schema.reserve_i64_local(function);
        let radix = schema.reserve_i64_local(function);
        let digit = schema.reserve_i64_local(function);
        let carry = schema.reserve_i64_local(function);
        let limb = schema.reserve_i64_local(function);
        let low = schema.reserve_i64_local(function);
        let high = schema.reserve_i64_local(function);
        let capacity = schema.reserve_i32_local(function);
        let count = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let negative = schema.reserve_i32_local(function);
        let signed = schema.reserve_i32_local(function);
        let empty = schema.reserve_i32_local(function);
        self.emit_gc_string_trim_range(string, start, end, function);
        function.instruction(&Instruction::I32Const(1));
        valid.store(function);
        function.instruction(&Instruction::I32Const(0));
        negative.store(function);
        function.instruction(&Instruction::I32Const(0));
        signed.store(function);
        start.load(function);
        end.load(function);
        function.instruction(&Instruction::I64Eq);
        empty.store(function);
        function.instruction(&Instruction::I64Const(10));
        radix.store(function);
        start.load(function);
        end.load(function);
        function.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_gc_string_code_unit_i32(string, start, function);
        function.instruction(&Instruction::I64ExtendI32U);
        unit.store(function);
        unit.load(function);
        function.instruction(&Instruction::I64Const(b'-' as i64));
        function.instruction(&Instruction::I64Eq);
        unit.load(function);
        function.instruction(&Instruction::I64Const(b'+' as i64));
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I32Const(1));
        signed.store(function);
        unit.load(function);
        function.instruction(&Instruction::I64Const(b'-' as i64));
        function.instruction(&Instruction::I64Eq);
        negative.store(function);
        start.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        start.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        start.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        end.load(function);
        function.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_gc_string_code_unit_i32(string, start, function);
        function.instruction(&Instruction::I32Const(b'0' as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        start.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        cursor.store(function);
        self.emit_gc_string_code_unit_i32(string, cursor, function);
        function.instruction(&Instruction::I64ExtendI32U);
        unit.store(function);
        for (lower, upper, base) in [(b'x', b'X', 16), (b'o', b'O', 8), (b'b', b'B', 2)] {
            unit.load(function);
            function.instruction(&Instruction::I64Const(lower as i64));
            function.instruction(&Instruction::I64Eq);
            unit.load(function);
            function.instruction(&Instruction::I64Const(upper as i64));
            function.instruction(&Instruction::I64Eq);
            function.instruction(&Instruction::I32Or);
            self.open_frame(ControlFrameKind::If, function);
            signed.load(function);
            function.instruction(&Instruction::I32Eqz);
            valid.store(function);
            function.instruction(&Instruction::I64Const(base));
            radix.store(function);
            start.load(function);
            function.instruction(&Instruction::I64Const(2));
            function.instruction(&Instruction::I64Add);
            start.store(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        // Empty whitespace is zero; a sign or radix prefix must have a digit.
        start.load(function);
        end.load(function);
        function.instruction(&Instruction::I64Eq);
        empty.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I32Const(0));
        valid.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        end.load(function);
        start.load(function);
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I64Const(16));
        function.instruction(&Instruction::I64DivU);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::I32WrapI64);
        capacity.store(function);
        let buffer = crate::gc_types::BigIntConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            capacity,
            function,
        );
        function.instruction(&Instruction::I32Const(1));
        count.store(function);
        self.open_frame(ControlFrameKind::Block, function);
        self.open_frame(ControlFrameKind::Loop, function);
        valid.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        start.load(function);
        end.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        self.emit_gc_string_code_unit_i32(string, start, function);
        function.instruction(&Instruction::I64ExtendI32U);
        unit.store(function);
        self.emit_numeric_ascii_digit_i64(unit, digit, function);
        digit.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64LtU);
        valid.store(function);
        valid.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        digit.load(function);
        carry.store(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        self.open_frame(ControlFrameKind::Block, function);
        self.open_frame(ControlFrameKind::Loop, function);
        index.load(function);
        count.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        buffer.read(index, limb, schema, function);
        limb.load(function);
        function.instruction(&Instruction::I64Const(0xffff_ffff));
        function.instruction(&Instruction::I64And);
        radix.load(function);
        function.instruction(&Instruction::I64Mul);
        carry.load(function);
        function.instruction(&Instruction::I64Add);
        low.store(function);
        limb.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64ShrU);
        radix.load(function);
        function.instruction(&Instruction::I64Mul);
        low.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64ShrU);
        function.instruction(&Instruction::I64Add);
        high.store(function);
        low.load(function);
        function.instruction(&Instruction::I64Const(0xffff_ffff));
        function.instruction(&Instruction::I64And);
        high.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64Shl);
        function.instruction(&Instruction::I64Or);
        limb.store(function);
        buffer.write(index, limb, schema, function);
        high.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64ShrU);
        carry.store(function);
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        index.store(function);
        function.instruction(&Instruction::Br(0));
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        carry.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        buffer.write(count, carry, schema, function);
        count.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        count.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        start.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        start.store(function);
        function.instruction(&Instruction::Br(0));
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        let parsed = schema
            .reserve_gc_local(function)
            .initialize(buffer.publish(negative, schema, function), function);
        valid.load(function);
        self.open_frame(ControlFrameKind::If, function);
        output.set_reference(&parsed, schema, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        parsed.clear(function);
        for local in [empty, signed, negative, index, count, capacity] {
            schema.release_i32_local(local, function);
        }
        for local in [
            high, low, limb, carry, digit, radix, unit, cursor, end, start,
        ] {
            schema.release_i64_local(local, function);
        }
        Ok(())
    }

    pub(crate) fn emit_canonical_numeric_index_string(
        &mut self,
        string: &GcLocal<StringValue>,
        number: I64Local,
        canonical: I32Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let minus_zero = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("-0", function)?,
            function,
        );
        self.emit_string_payload_equality_i32(string, &minus_zero, function);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I64Const((-0.0_f64).to_bits() as i64));
        number.store(function);
        function.instruction(&Instruction::I32Const(1));
        canonical.store(function);
        function.instruction(&Instruction::Else);
        self.emit_string_to_number_payload(string, number, function)?;
        let converted = schema.reserve_gc_local(function).initialize(
            self.emit_number_to_string_payload(number, function)?,
            function,
        );
        self.emit_string_payload_equality_i32(string, &converted, function);
        canonical.store(function);
        converted.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        minus_zero.clear(function);
        Ok(())
    }

    pub(crate) fn emit_string_to_number_payload(
        &mut self,
        string: &GcLocal<StringValue>,
        output_local: crate::gc_types::I64Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.outline_string_to_number {
            schema
                .call_helper(
                    crate::runtime_helpers::StringToNumberArguments::new(string),
                    self.runtime_helper_base()?,
                    function,
                )
                .store(output_local, function);
            return Ok(());
        }
        let start_local = schema.reserve_i64_local(function);
        let end_local = schema.reserve_i64_local(function);
        let index_local = schema.reserve_i64_local(function);
        let byte_local = schema.reserve_i64_local(function);
        let digit_local = schema.reserve_i64_local(function);
        let significand_local = schema.reserve_i64_local(function);
        let saw_digit_local = schema.reserve_i64_local(function);
        let dot_seen_local = schema.reserve_i64_local(function);
        let negative_local = schema.reserve_i64_local(function);
        let invalid_local = schema.reserve_i64_local(function);
        let exponent_saw_digit_local = schema.reserve_i64_local(function);
        let infinity_match_local = schema.reserve_i64_local(function);
        let decimal_start_local = schema.reserve_i64_local(function);
        let radix_local = schema.reserve_i64_local(function);
        let radix_scale_local = schema.reserve_i64_local(function);
        let discarded_nonzero_local = schema.reserve_i64_local(function);
        let read_index = schema.reserve_i64_local(function);
        let length = schema.reserve_i32_local(function);
        self.emit_string_length_i32(string, function);
        length.store(function);
        let code_units = self.is_pruned_for_size().then(|| {
            schema
                .reserve_gc_local::<crate::gc_types::CodeUnitArray, crate::gc_types::NonNullable>(
                    function,
                )
                .initialize(self.emit_string_code_units(string, function), function)
        });
        let read_code_unit_i32 =
            |builder: &Self, idx: crate::gc_types::I64Local, function: &mut Function| {
                if let Some(units) = code_units.as_ref() {
                    let idx32 = schema.reserve_i32_local(function);
                    idx.load(function);
                    function.instruction(&Instruction::I32WrapI64);
                    idx32.store(function);
                    let _ = schema
                        .array_type::<crate::gc_types::CodeUnitArray>()
                        .read(units, idx32, schema, function);
                    schema.release_i32_local(idx32, function);
                } else {
                    builder.emit_gc_string_code_unit_i32(string, idx, function);
                }
            };
        let converted = self.open_frame(ControlFrameKind::Block, function);
        if !self.is_pruned_for_size() {
            self.emit_short_decimal_integer_or_fall_through(
                string,
                length,
                significand_local,
                output_local,
                converted,
                function,
            );
        }
        length.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        end_local.store(function);
        schema.release_i32_local(length, function);
        function.instruction(&Instruction::I64Const(0));
        start_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        start_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        read_code_unit_i32(self, start_local, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        self.emit_ecmascript_whitespace_i32(byte_local, function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        start_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        start_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        start_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        end_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Sub);
        index_local.store(function);
        read_code_unit_i32(self, index_local, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        self.emit_ecmascript_whitespace_i32(byte_local, function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        index_local.load(function);
        end_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        start_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::I64ReinterpretF64);
        output_local.store(function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I64Const(0));
        radix_local.store(function);
        end_local.load(function);
        start_local.load(function);
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I64Const(2));
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        start_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I32Const(b'0' as i32));
        function.instruction(&Instruction::I32Eq);
        start_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        for (lower, upper, radix) in [(b'b', b'B', 2), (b'o', b'O', 8), (b'x', b'X', 16)] {
            byte_local.load(function);
            function.instruction(&Instruction::I64Const(lower as i64));
            function.instruction(&Instruction::I64Eq);
            byte_local.load(function);
            function.instruction(&Instruction::I64Const(upper as i64));
            function.instruction(&Instruction::I64Eq);
            function.instruction(&Instruction::I32Or);
            function.instruction(&Instruction::If(BlockType::Empty));
            function.instruction(&Instruction::I64Const(radix));
            radix_local.store(function);
            function.instruction(&Instruction::End);
        }
        radix_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::If(BlockType::Empty));
        start_local.load(function);
        function.instruction(&Instruction::I64Const(2));
        function.instruction(&Instruction::I64Add);
        start_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        significand_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        discarded_nonzero_local.store(function);
        function.instruction(&Instruction::F64Const(Ieee64::from(1.0)));
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_scale_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        saw_digit_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        invalid_local.store(function);
        start_local.load(function);
        index_local.store(function);

        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        index_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        self.emit_numeric_ascii_digit_i64(byte_local, digit_local, function);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::I64GeS);
        digit_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        saw_digit_local.store(function);
        // Appending at most four bits below this threshold cannot overflow u64.
        // Once retained, the integer has guard bits below binary64 precision;
        // discarded nonzero digits distinguish an exact tie from rounding up.
        significand_local.load(function);
        function.instruction(&Instruction::I64Const(1_i64 << 57));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        significand_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64Mul);
        digit_local.load(function);
        function.instruction(&Instruction::I64Add);
        significand_local.store(function);
        function.instruction(&Instruction::Else);
        discarded_nonzero_local.load(function);
        digit_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Or);
        discarded_nonzero_local.store(function);
        radix_scale_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_local.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::F64Mul);
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_scale_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I64Const(1));
        invalid_local.store(function);
        end_local.load(function);
        index_local.store(function);
        function.instruction(&Instruction::End);
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        invalid_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        saw_digit_local.load(function);
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::I64Ne);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        significand_local.load(function);
        discarded_nonzero_local.load(function);
        function.instruction(&Instruction::I64Or);
        function.instruction(&Instruction::F64ConvertI64U);
        radix_scale_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Mul);
        function.instruction(&Instruction::I64ReinterpretF64);
        output_local.store(function);
        function.instruction(&Instruction::Else);
        self.emit_nan_payload(function);
        output_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        start_local.load(function);
        decimal_start_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        negative_local.store(function);
        start_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'+' as i64));
        function.instruction(&Instruction::I64Eq);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'-' as i64));
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'-' as i64));
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I64ExtendI32U);
        negative_local.store(function);
        start_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        start_local.store(function);
        function.instruction(&Instruction::End);

        function.instruction(&Instruction::I64Const(0));
        infinity_match_local.store(function);
        start_local.load(function);
        function.instruction(&Instruction::I64Const(8));
        function.instruction(&Instruction::I64Add);
        end_local.load(function);
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        infinity_match_local.store(function);
        for (offset, byte) in b"Infinity".iter().copied().enumerate() {
            start_local.load(function);
            function.instruction(&Instruction::I64Const(offset as i64));
            function.instruction(&Instruction::I64Add);
            read_index.store(function);
            read_code_unit_i32(self, read_index, function);
            function.instruction(&Instruction::I64ExtendI32U);
            byte_local.store(function);
            infinity_match_local.load(function);
            byte_local.load(function);
            function.instruction(&Instruction::I64Const(byte as i64));
            function.instruction(&Instruction::I64Eq);
            function.instruction(&Instruction::I64ExtendI32U);
            function.instruction(&Instruction::I64And);
            infinity_match_local.store(function);
        }
        function.instruction(&Instruction::End);

        infinity_match_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::If(BlockType::Empty));
        negative_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::If(BlockType::Result(ValType::F64)));
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::NEG_INFINITY)));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::I64ReinterpretF64);
        output_local.store(function);
        function.instruction(&Instruction::Else);

        function.instruction(&Instruction::I64Const(0));
        saw_digit_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        dot_seen_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        invalid_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        exponent_saw_digit_local.store(function);
        start_local.load(function);
        index_local.store(function);

        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));

        index_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);

        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64GeU);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'9' as i64));
        function.instruction(&Instruction::I64LeU);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        saw_digit_local.store(function);
        function.instruction(&Instruction::Else);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'.' as i64));
        function.instruction(&Instruction::I64Eq);
        dot_seen_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        dot_seen_local.store(function);
        function.instruction(&Instruction::Else);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'e' as i64));
        function.instruction(&Instruction::I64Eq);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'E' as i64));
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I32Or);
        saw_digit_local.load(function);
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::I64Ne);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        index_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        index_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'+' as i64));
        function.instruction(&Instruction::I64Eq);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'-' as i64));
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        end_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        index_local.load(function);
        read_index.store(function);
        read_code_unit_i32(self, read_index, function);
        function.instruction(&Instruction::I64ExtendI32U);
        byte_local.store(function);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64GeU);
        byte_local.load(function);
        function.instruction(&Instruction::I64Const(b'9' as i64));
        function.instruction(&Instruction::I64LeU);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        exponent_saw_digit_local.store(function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I64Const(1));
        invalid_local.store(function);
        end_local.load(function);
        index_local.store(function);
        function.instruction(&Instruction::End);
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        exponent_saw_digit_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I64Const(1));
        invalid_local.store(function);
        function.instruction(&Instruction::End);
        end_local.load(function);
        index_local.store(function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I64Const(1));
        invalid_local.store(function);
        end_local.load(function);
        index_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        invalid_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        saw_digit_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        let decimal = schema.reserve_gc_local(function).initialize(
            self.emit_gc_string_slice(string, decimal_start_local, end_local, function),
            function,
        );
        schema
            .call_helper(
                crate::runtime_helpers::DecimalToBinary64Arguments::new(&decimal),
                self.runtime_helper_base()?,
                function,
            )
            .store(output_local, function);
        decimal.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_nan_payload(function);
        output_local.store(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if let Some(units) = code_units {
            units.clear(function);
        }
        schema.release_i64_local(read_index, function);
        schema.release_i64_local(discarded_nonzero_local, function);
        schema.release_i64_local(radix_scale_local, function);
        schema.release_i64_local(radix_local, function);
        schema.release_i64_local(decimal_start_local, function);
        schema.release_i64_local(infinity_match_local, function);
        schema.release_i64_local(exponent_saw_digit_local, function);
        schema.release_i64_local(invalid_local, function);
        schema.release_i64_local(negative_local, function);
        schema.release_i64_local(dot_seen_local, function);
        schema.release_i64_local(saw_digit_local, function);
        schema.release_i64_local(significand_local, function);
        schema.release_i64_local(digit_local, function);
        schema.release_i64_local(byte_local, function);
        schema.release_i64_local(index_local, function);
        schema.release_i64_local(end_local, function);
        schema.release_i64_local(start_local, function);
        Ok(())
    }

    fn emit_short_decimal_integer_or_fall_through(
        &mut self,
        string: &GcLocal<StringValue>,
        length: I32Local,
        magnitude: I64Local,
        output: I64Local,
        converted: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        length.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        output.set_constant(0, f);
        self.emit_branch_to_target(converted, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let full_parser = self.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        f.instruction(&Instruction::I32Const(16));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(full_parser, f);
        let latin1 = s.reserve_gc_local(f).initialize(
            string.sealed_subtype_or_branch::<crate::gc_types::Latin1String>(
                s,
                self.local_branch_label(full_parser),
                f,
            ),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(crate::gc_types::Latin1StringSchema::BYTES)
                .read(&latin1, s, f)
                .reference(),
            f,
        );
        let offset = s.reserve_i32_local(f);
        s.field(crate::gc_types::Latin1StringSchema::OFFSET)
            .read(&latin1, s, f)
            .store(offset, f);
        latin1.clear(f);
        let cursor = s.reserve_i32_local(f);
        let negative = s.reserve_i32_local(f);
        let digit = s.reserve_i32_local(f);
        let read_idx = s.reserve_i32_local(f);
        let byte_array = s.array_type::<crate::gc_types::ByteArray>();
        let _ = byte_array.read(&bytes, offset, s, f);
        f.instruction(&Instruction::I32Const(b'-' as i32));
        f.instruction(&Instruction::I32Eq);
        negative.store(f);
        negative.load(f);
        cursor.store(f);
        // The unsigned check admits exactly 1–15 digits after the sign.
        length.load(f);
        negative.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(14));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(full_parser, f);
        magnitude.set_constant(0, f);
        f.instruction(&Instruction::Loop(BlockType::Empty));
        let next = f.label_depth();
        offset.load(f);
        cursor.load(f);
        f.instruction(&Instruction::I32Add);
        read_idx.store(f);
        let _ = byte_array.read(&bytes, read_idx, s, f);
        f.instruction(&Instruction::I32Const(b'0' as i32));
        f.instruction(&Instruction::I32Sub);
        digit.store(f);
        digit.load(f);
        f.instruction(&Instruction::I32Const(9));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(full_parser, f);
        magnitude.load(f);
        f.instruction(&Instruction::I64Const(10));
        f.instruction(&Instruction::I64Mul);
        digit.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Add);
        magnitude.store(f);
        cursor.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        cursor.store(f);
        cursor.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        f.branch_if_to_label(next);
        f.instruction(&Instruction::End);
        // The magnitude fits in a signed i64 and converts exactly. Inserting
        // the sign bit after conversion also preserves "-0" and "-00".
        magnitude.load(f);
        f.instruction(&Instruction::F64ConvertI64S);
        f.instruction(&Instruction::I64ReinterpretF64);
        negative.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(63));
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Or);
        output.store(f);
        self.emit_branch_to_target(converted, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for local in [read_idx, digit, negative, cursor, offset] {
            s.release_i32_local(local, f);
        }
        bytes.clear(f);
    }

    pub(crate) fn emit_gc_string_code_unit_i32(
        &self,
        string: &GcLocal<StringValue>,
        index: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let ordinal = schema.reserve_i32_local(function);
        index.load(function);
        function.instruction(&Instruction::I32WrapI64);
        ordinal.store(function);
        self.emit_string_code_unit_at_i32(string, ordinal, function);
        schema.release_i32_local(ordinal, function);
    }

    pub(crate) fn emit_ecmascript_whitespace_i32(
        &self,
        unit: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        function.instruction(&Instruction::I32Const(0));
        for code in [
            0x0009, 0x000a, 0x000b, 0x000c, 0x000d, 0x0020, 0x00a0, 0x1680, 0x2000, 0x2001, 0x2002,
            0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200a, 0x2028, 0x2029, 0x202f,
            0x205f, 0x3000, 0xfeff,
        ] {
            unit.load(function);
            function.instruction(&Instruction::I64Const(code));
            function.instruction(&Instruction::I64Eq);
            function.instruction(&Instruction::I32Or);
        }
    }

    fn emit_numeric_ascii_digit_i64(
        &self,
        unit: crate::gc_types::I64Local,
        digit: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        function.instruction(&Instruction::I64Const(-1));
        digit.store(function);
        for (first, last, adjustment) in [
            (b'0', b'9', i64::from(b'0')),
            (b'a', b'f', i64::from(b'a') - 10),
            (b'A', b'F', i64::from(b'A') - 10),
        ] {
            unit.load(function);
            function.instruction(&Instruction::I64Const(i64::from(first)));
            function.instruction(&Instruction::I64GeU);
            unit.load(function);
            function.instruction(&Instruction::I64Const(i64::from(last)));
            function.instruction(&Instruction::I64LeU);
            function.instruction(&Instruction::I32And);
            function.instruction(&Instruction::If(BlockType::Empty));
            unit.load(function);
            function.instruction(&Instruction::I64Const(adjustment));
            function.instruction(&Instruction::I64Sub);
            digit.store(function);
            function.instruction(&Instruction::End);
        }
    }

    /// Select an already-validated UTF-16 interval. A full-span result reuses
    /// the immutable value; non-empty strict subranges use zero-copy slicing
    /// when retention-safe and copy into exact-size backing otherwise.
    pub(crate) fn emit_gc_string_slice(
        &self,
        string: &GcLocal<StringValue>,
        start: crate::gc_types::I64Local,
        end: crate::gc_types::I64Local,
        function: &mut Function,
    ) -> crate::gc_types::GcStackReference<StringValue> {
        let schema = self.runtime_schema();
        let result = schema
            .reserve_gc_local(function)
            .initialize(string.load(schema, function), function);
        start.load(function);
        function.instruction(&Instruction::I64Eqz);
        end.load(function);
        self.emit_string_length_i32(string, function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        let span = schema.reserve_i32_local(function);
        // Empty or reversed intervals produce an empty Latin1String without
        // touching the source backing.
        start.load(function);
        end.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::If(BlockType::Empty));
        span.set_constant(0, function);
        let empty = crate::gc_types::Latin1StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            span,
            function,
        );
        result.replace(empty.publish(schema, function), function);
        function.instruction(&Instruction::Else);
        let start32 = schema.reserve_i32_local(function);
        start.load(function);
        function.instruction(&Instruction::I32WrapI64);
        start32.store(function);
        end.load(function);
        start.load(function);
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I32WrapI64);
        span.store(function);
        if self.is_pruned_for_size() {
            let source_units = schema
                .reserve_gc_local::<crate::gc_types::CodeUnitArray, crate::gc_types::NonNullable>(
                    function,
                )
                .initialize(self.emit_string_code_units(string, function), function);
            let zero = schema.reserve_i32_local(function);
            zero.set_constant(0, function);
            let copy = crate::gc_types::StringConstruction::allocate(
                schema,
                schema.reserve_gc_local(function),
                span,
                function,
            );
            copy.copy_units_range_compact(zero, &source_units, start32, span, schema, function);
            result.replace(copy.publish(schema, function), function);
            schema.release_i32_local(zero, function);
            source_units.clear(function);
        } else {
            result.replace(
                crate::gc_types::emit_non_empty_string_subslice(
                    string, start32, span, schema, function,
                ),
                function,
            );
        }
        schema.release_i32_local(start32, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(span, function);
        function.instruction(&Instruction::End);
        let selected = result.load(schema, function);
        result.clear(function);
        selected
    }

    pub(crate) fn compile_loose_equality_i32(
        &mut self,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // Two Numbers are loosely equal exactly when strictly equal.
        if self.try_compile_int32_equality_i32(lhs, rhs, function)?
            || self.try_compile_typeof_comparison_i32(lhs, rhs, function)?
            || self.try_compile_loose_nullish_comparison_i32(lhs, rhs, function)?
        {
            return Ok(());
        }
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        self.compile_expr_to_value(lhs, &left, function)?;
        self.compile_expr_to_value(rhs, &right, function)?;
        self.emit_loose_tagged_equality_i32(&left, &right, function)?;
        right.clear(function);
        left.clear(function);
        Ok(())
    }

    fn emit_loose_tagged_equality_kernel_i32(
        &mut self,
        lhs: &ValueLocals,
        rhs: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        let result = schema.reserve_i32_local(function);
        let bigint_locals = self.has_bigint().then(|| {
            (
                schema.reserve_i32_local(function),
                schema.reserve_i32_local(function),
            )
        });
        left.copy_from(lhs, function);
        right.copy_from(rhs, function);
        function.instruction(&Instruction::I32Const(0));
        result.store(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        self.open_frame(ControlFrameKind::Loop, function);
        left.tag().load(function);
        right.tag().load(function);
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_tagged_payload_equality_i32(&left, &right, function)?;
        result.store(function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.compile_nullish_tagged_i32(left.tag(), function)?;
        self.compile_nullish_tagged_i32(right.tag(), function)?;
        function.instruction(&Instruction::I32And);
        self.compile_nullish_tagged_i32(left.tag(), function)?;
        self.emit_is_htmldda_function_i32(&right, function)?;
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Or);
        self.compile_nullish_tagged_i32(right.tag(), function)?;
        self.emit_is_htmldda_function_i32(&left, function)?;
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I32Const(1));
        result.store(function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        for value in [&left, &right] {
            self.emit_value_tag_is_i32(value, WasmRuntimeValueTag::Boolean, function);
            self.open_frame(ControlFrameKind::If, function);
            value.scalar().load(function);
            function.instruction(&Instruction::F64ConvertI64U);
            function.instruction(&Instruction::I64ReinterpretF64);
            value.scalar().store(function);
            value.set_number(value.scalar(), function);
            // The loop label remains outside the emitted If.
            function.instruction(&Instruction::Br(1));
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        for (string_side, other) in [(&left, &right), (&right, &left)] {
            self.emit_value_tag_is_i32(string_side, WasmRuntimeValueTag::String, function);
            self.emit_value_tag_is_i32(other, WasmRuntimeValueTag::Number, function);
            function.instruction(&Instruction::I32And);
            self.open_frame(ControlFrameKind::If, function);
            let string = schema.reserve_gc_local(function).initialize(
                string_side.cast_reference::<StringValue>(schema, function),
                function,
            );
            let number = schema.reserve_i64_local(function);
            self.emit_string_to_number_payload(&string, number, function)?;
            string_side.set_number(number, function);
            schema.release_i64_local(number, function);
            string.clear(function);
            function.instruction(&Instruction::Br(1));
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            if self.has_bigint() {
                self.emit_value_tag_is_i32(string_side, WasmRuntimeValueTag::String, function);
                self.emit_value_tag_is_i32(other, WasmRuntimeValueTag::BigInt, function);
                function.instruction(&Instruction::I32And);
                self.open_frame(ControlFrameKind::If, function);
                let string = schema.reserve_gc_local(function).initialize(
                    string_side.cast_reference::<StringValue>(schema, function),
                    function,
                );
                let parsed = schema.reserve_value_local(function);
                let valid = schema.reserve_i32_local(function);
                self.emit_string_to_bigint_locals(&string, &parsed, valid, function)?;
                string_side.copy_from(&parsed, function);
                valid.load(function);
                schema.release_i32_local(valid, function);
                parsed.clear(function);
                string.clear(function);
                self.open_frame(ControlFrameKind::If, function);
                function.instruction(&Instruction::Br(2));
                function.instruction(&Instruction::Else);
                self.emit_branch_to_target(exit, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        if let Some((comparison, unordered)) = bigint_locals {
            for (bigint_side, number_side) in [(&left, &right), (&right, &left)] {
                self.emit_value_tag_is_i32(bigint_side, WasmRuntimeValueTag::BigInt, function);
                self.emit_value_tag_is_i32(number_side, WasmRuntimeValueTag::Number, function);
                function.instruction(&Instruction::I32And);
                self.open_frame(ControlFrameKind::If, function);
                let bigint = schema.reserve_gc_local(function).initialize(
                    bigint_side.cast_reference::<BigIntValue>(schema, function),
                    function,
                );
                self.emit_bigint_number_compare(
                    &bigint,
                    number_side.scalar(),
                    comparison,
                    unordered,
                    function,
                )?;
                comparison.load(function);
                function.instruction(&Instruction::I32Eqz);
                unordered.load(function);
                function.instruction(&Instruction::I32Eqz);
                function.instruction(&Instruction::I32And);
                result.store(function);
                bigint.clear(function);
                self.emit_branch_to_target(exit, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        for (object, primitive) in [(&left, &right), (&right, &left)] {
            self.emit_is_heap_object_like_tag_i32(object.tag(), function);
            self.emit_is_primitive_tag_i32(primitive.tag(), function);
            self.compile_nullish_tagged_i32(primitive.tag(), function)?;
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::I32And);
            function.instruction(&Instruction::I32And);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_tagged_to_primitive_locals_pending(
                ToPrimitiveHint::Default,
                object,
                &pending,
                function,
            )?;
            self.finish_to_primitive_operation(
                ToPrimitiveAbruptRoute::ActiveHandler,
                &pending,
                function,
            )?;
            object.copy_from(pending.value(), function);
            function.instruction(&Instruction::Br(1));
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        result.load(function);
        if let Some((comparison, unordered)) = bigint_locals {
            schema.release_i32_local(unordered, function);
            schema.release_i32_local(comparison, function);
        }
        schema.release_i32_local(result, function);
        pending.clear(function);
        right.clear(function);
        left.clear(function);
        Ok(())
    }

    fn emit_value_tag_is_i32(
        &self,
        value: &ValueLocals,
        tag: WasmRuntimeValueTag,
        function: &mut Function,
    ) {
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(tag as i32));
        function.instruction(&Instruction::I32Eq);
    }

    pub(crate) fn emit_bigint_compare(
        &mut self,
        left: &GcLocal<BigIntValue>,
        right: &GcLocal<BigIntValue>,
        result: I32Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let left_sign = schema.reserve_i32_local(function);
        let right_sign = schema.reserve_i32_local(function);
        let left_len = schema.reserve_i32_local(function);
        let right_len = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let left_limb = schema.reserve_i64_local(function);
        let right_limb = schema.reserve_i64_local(function);
        schema
            .struct_type::<BigIntValue>()
            .field(BigIntValueSchema::NEGATIVE)
            .read(left, schema, function)
            .store(left_sign, function);
        schema
            .struct_type::<BigIntValue>()
            .field(BigIntValueSchema::NEGATIVE)
            .read(right, schema, function)
            .store(right_sign, function);
        let left_limbs = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<BigIntValue>()
                .field(BigIntValueSchema::LIMBS)
                .read(left, schema, function)
                .reference(),
            function,
        );
        let right_limbs = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<BigIntValue>()
                .field(BigIntValueSchema::LIMBS)
                .read(right, schema, function)
                .reference(),
            function,
        );
        schema
            .array_type::<BigIntLimbArray>()
            .length(&left_limbs, schema, function);
        left_len.store(function);
        schema
            .array_type::<BigIntLimbArray>()
            .length(&right_limbs, schema, function);
        right_len.store(function);
        function.instruction(&Instruction::I32Const(0));
        result.store(function);
        left_sign.load(function);
        right_sign.load(function);
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        left_sign.load(function);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::End);
        result.store(function);
        function.instruction(&Instruction::Else);
        left_len.load(function);
        right_len.load(function);
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        left_len.load(function);
        right_len.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::End);
        result.store(function);
        function.instruction(&Instruction::Else);
        left_len.load(function);
        index.store(function);
        self.open_frame(ControlFrameKind::Block, function);
        self.open_frame(ControlFrameKind::Loop, function);
        index.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        index.store(function);
        schema
            .array_type::<BigIntLimbArray>()
            .read(&left_limbs, index, schema, function)
            .store_i64(left_limb, function);
        schema
            .array_type::<BigIntLimbArray>()
            .read(&right_limbs, index, schema, function)
            .store_i64(right_limb, function);
        left_limb.load(function);
        right_limb.load(function);
        function.instruction(&Instruction::I64Ne);
        self.open_frame(ControlFrameKind::If, function);
        left_limb.load(function);
        right_limb.load(function);
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::End);
        result.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        result.load(function);
        function.instruction(&Instruction::BrIf(1));
        function.instruction(&Instruction::Br(0));
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        left_sign.load(function);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I32Const(0));
        result.load(function);
        function.instruction(&Instruction::I32Sub);
        result.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        right_limbs.clear(function);
        left_limbs.clear(function);
        schema.release_i64_local(right_limb, function);
        schema.release_i64_local(left_limb, function);
        for local in [index, right_len, left_len, right_sign, left_sign] {
            schema.release_i32_local(local, function);
        }
    }

    /// Compare an exact integer against binary64 without rounding the integer.
    /// Only the finite Number's integral part is converted to canonical limbs.
    fn emit_bigint_number_compare(
        &mut self,
        bigint: &GcLocal<BigIntValue>,
        number: I64Local,
        result: I32Local,
        unordered: I32Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let truncated = schema.reserve_i64_local(function);
        let pending = schema.reserve_completion(function);
        function.instruction(&Instruction::I32Const(0));
        unordered.store(function);
        function.instruction(&Instruction::I32Const(0));
        result.store(function);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::I32Const(1));
        unordered.store(function);
        function.instruction(&Instruction::Else);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Abs);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        function.instruction(&Instruction::F64Eq);
        self.open_frame(ControlFrameKind::If, function);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Gt);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::End);
        result.store(function);
        function.instruction(&Instruction::Else);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Trunc);
        function.instruction(&Instruction::I64ReinterpretF64);
        truncated.store(function);
        self.emit_number_to_bigint_locals(truncated, &pending, function)?;
        let integer = schema.reserve_gc_local(function).initialize(
            pending
                .value()
                .cast_reference::<BigIntValue>(schema, function),
            function,
        );
        self.emit_bigint_compare(bigint, &integer, result, function);
        integer.clear(function);
        result.load(function);
        function.instruction(&Instruction::I32Eqz);
        number.load(function);
        truncated.load(function);
        function.instruction(&Instruction::I64Ne);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Gt);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::End);
        result.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        pending.clear(function);
        schema.release_i64_local(truncated, function);
        Ok(())
    }

    fn emit_primitive_to_number_or_bigint(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.has_bigint() {
            self.emit_value_tag_is_i32(input, WasmRuntimeValueTag::BigInt, function);
            self.open_frame(ControlFrameKind::If, function);
            result.set_normal(input, function);
            function.instruction(&Instruction::Else);
            self.emit_primitive_to_number_completion(input, result, false, function)?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        } else {
            self.emit_primitive_to_number_completion(input, result, false, function)?;
        }
        Ok(())
    }

    pub(crate) fn emit_string_payload_utf16_compare_i32(
        &mut self,
        left: &GcLocal<StringValue>,
        right: &GcLocal<StringValue>,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let index = schema.reserve_i32_local(function);
        let left_len = schema.reserve_i32_local(function);
        let right_len = schema.reserve_i32_local(function);
        let lhs = schema.reserve_i32_local(function);
        let rhs = schema.reserve_i32_local(function);
        let result = schema.reserve_i32_local(function);
        self.emit_string_length_i32(left, function);
        left_len.store(function);
        self.emit_string_length_i32(right, function);
        right_len.store(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        function.instruction(&Instruction::I32Const(0));
        result.store(function);

        // Hot path: both operands are Latin1String -> compare BYTES directly.
        self.emit_string_is_latin1_i32(left, function);
        self.emit_string_is_latin1_i32(right, function);
        function.instruction(&Instruction::I32And);
        function.likely(&Instruction::If(BlockType::Empty));
        {
            let l_off = schema.reserve_i32_local(function);
            let r_off = schema.reserve_i32_local(function);
            let l_str = schema.reserve_gc_local(function).initialize(
                left.load(schema, function)
                    .cast_subtype::<crate::gc_types::Latin1String>(schema, function),
                function,
            );
            let l_bytes = schema.reserve_gc_local(function).initialize(
                schema
                    .field(crate::gc_types::Latin1StringSchema::BYTES)
                    .read(&l_str, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(crate::gc_types::Latin1StringSchema::OFFSET)
                .read(&l_str, schema, function)
                .store(l_off, function);
            l_str.clear(function);

            let r_str = schema.reserve_gc_local(function).initialize(
                right
                    .load(schema, function)
                    .cast_subtype::<crate::gc_types::Latin1String>(schema, function),
                function,
            );
            let r_bytes = schema.reserve_gc_local(function).initialize(
                schema
                    .field(crate::gc_types::Latin1StringSchema::BYTES)
                    .read(&r_str, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(crate::gc_types::Latin1StringSchema::OFFSET)
                .read(&r_str, schema, function)
                .store(r_off, function);
            r_str.clear(function);

            let byte_array = schema.array_type::<crate::gc_types::ByteArray>();
            let read_idx = schema.reserve_i32_local(function);
            function.instruction(&Instruction::Block(BlockType::Empty));
            function.instruction(&Instruction::Loop(BlockType::Empty));
            index.load(function);
            left_len.load(function);
            function.instruction(&Instruction::I32GeU);
            index.load(function);
            right_len.load(function);
            function.instruction(&Instruction::I32GeU);
            function.instruction(&Instruction::I32Or);
            function.instruction(&Instruction::BrIf(1));
            l_off.load(function);
            index.load(function);
            function.instruction(&Instruction::I32Add);
            read_idx.store(function);
            byte_array
                .read(&l_bytes, read_idx, schema, function)
                .store(lhs, function);
            r_off.load(function);
            index.load(function);
            function.instruction(&Instruction::I32Add);
            read_idx.store(function);
            byte_array
                .read(&r_bytes, read_idx, schema, function)
                .store(rhs, function);
            lhs.load(function);
            rhs.load(function);
            function.instruction(&Instruction::I32Ne);
            function.instruction(&Instruction::If(BlockType::Empty));
            lhs.load(function);
            rhs.load(function);
            function.instruction(&Instruction::I32LtU);
            function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
            function.instruction(&Instruction::I32Const(-1));
            function.instruction(&Instruction::Else);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::End);
            result.store(function);
            function.instruction(&Instruction::Br(2));
            function.instruction(&Instruction::End);
            index.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            index.store(function);
            function.instruction(&Instruction::Br(0));
            function.instruction(&Instruction::End);
            function.instruction(&Instruction::End);
            schema.release_i32_local(read_idx, function);
            r_bytes.clear(function);
            l_bytes.clear(function);
            schema.release_i32_local(r_off, function);
            schema.release_i32_local(l_off, function);
        }
        function.instruction(&Instruction::Else);
        {
            let l = schema
                .reserve_gc_local(function)
                .initialize(self.emit_string_code_units(left, function), function);
            let r = schema
                .reserve_gc_local(function)
                .initialize(self.emit_string_code_units(right, function), function);
            function.instruction(&Instruction::Block(BlockType::Empty));
            function.instruction(&Instruction::Loop(BlockType::Empty));
            index.load(function);
            left_len.load(function);
            function.instruction(&Instruction::I32GeU);
            index.load(function);
            right_len.load(function);
            function.instruction(&Instruction::I32GeU);
            function.instruction(&Instruction::I32Or);
            function.instruction(&Instruction::BrIf(1));
            schema
                .array_type::<CodeUnitArray>()
                .read(&l, index, schema, function)
                .store(lhs, function);
            schema
                .array_type::<CodeUnitArray>()
                .read(&r, index, schema, function)
                .store(rhs, function);
            lhs.load(function);
            rhs.load(function);
            function.instruction(&Instruction::I32Ne);
            function.instruction(&Instruction::If(BlockType::Empty));
            lhs.load(function);
            rhs.load(function);
            function.instruction(&Instruction::I32LtU);
            function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
            function.instruction(&Instruction::I32Const(-1));
            function.instruction(&Instruction::Else);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::End);
            result.store(function);
            function.instruction(&Instruction::Br(2));
            function.instruction(&Instruction::End);
            index.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            index.store(function);
            function.instruction(&Instruction::Br(0));
            function.instruction(&Instruction::End);
            function.instruction(&Instruction::End);
            r.clear(function);
            l.clear(function);
        }
        function.instruction(&Instruction::End);
        result.load(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        left_len.load(function);
        right_len.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::Else);
        left_len.load(function);
        right_len.load(function);
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        result.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        result.load(function);
        for local in [result, rhs, lhs, right_len, left_len, index] {
            schema.release_i32_local(local, function);
        }
    }

    pub(crate) fn compile_typeof_payload(
        &mut self,
        expr: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let input = self.runtime_schema().reserve_value_local(function);
        self.compile_typeof_operand_to_value(expr, &input, function)?;
        self.emit_typeof_value(&input, output, function)?;
        input.clear(function);
        Ok(())
    }

    /// The value typeof classifies. A global identifier keeps its Reference
    /// to typeof, for which an unresolvable name is undefined; every other
    /// operand is evaluated as usual.
    pub(crate) fn compile_typeof_operand_to_value(
        &mut self,
        expr: &TypedExpr,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match &expr.expr {
            ExprIr::GlobalPropertyRead { name } => self.emit_global_property_read(
                name,
                crate::environments::environment_reference::EnvironmentIdentifierRead::Typeof,
                value,
                function,
            ),
            _ => self.compile_expr_to_value(expr, value, function),
        }
    }

    pub(crate) fn emit_typeof_value(
        &mut self,
        input: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let object = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("object", function)?,
            function,
        );
        output.set_reference(&object, schema, function);
        object.clear(function);
        for (tag, spelling) in [
            (WasmRuntimeValueTag::Undefined, "undefined"),
            (WasmRuntimeValueTag::Boolean, "boolean"),
            (WasmRuntimeValueTag::Number, "number"),
            (WasmRuntimeValueTag::BigInt, "bigint"),
            (WasmRuntimeValueTag::Symbol, "symbol"),
            (WasmRuntimeValueTag::String, "string"),
        ] {
            if tag == WasmRuntimeValueTag::BigInt && !self.has_bigint() {
                continue;
            }
            input.tag().load(function);
            function.instruction(&Instruction::I32Const(tag as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            let string = schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(spelling, function)?,
                function,
            );
            output.set_reference(&string, schema, function);
            string.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.emit_is_callable_i32(input, function)?;
        self.open_frame(ControlFrameKind::If, function);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("function", function)?,
            function,
        );
        output.set_reference(&string, schema, function);
        string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_is_htmldda_function_i32(input, function)?;
        self.open_frame(ControlFrameKind::If, function);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("undefined", function)?,
            function,
        );
        output.set_reference(&string, schema, function);
        string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// IsCallable from the tag first. A FunctionObject and a BoundFunction
    /// are exactly the Function-tagged references, and every one is callable;
    /// the only other callable is a Proxy whose target was callable, and a
    /// Proxy carries the Object tag (`javascript_tag`). No primitive, Array or
    /// Arguments value needs a reference test.
    pub(crate) fn emit_is_callable_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_proxy() {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
            function.instruction(&Instruction::I32Eq);
            return Ok(());
        }
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        self.emit_object_tag_is_callable_proxy_i32(value, function);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Whether the value is a Proxy with [[Call]]: 0 for every tag but Object
    /// without a reference test.
    pub(crate) fn emit_object_tag_is_callable_proxy_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        if !self.has_proxy() {
            function.instruction(&Instruction::I32Const(0));
            return;
        }
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Object.tag()));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        self.emit_object_tag_proxy_call_capability_i32(value, function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
    }

    /// [[Call]] presence of an Object-tagged value: only a Proxy can have it,
    /// and a Proxy's call capability is fixed when it is created.
    pub(crate) fn emit_object_tag_proxy_call_capability_i32(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        if !self.has_proxy() {
            function.instruction(&Instruction::I32Const(0));
            return;
        }
        let schema = self.runtime_schema();
        value.reference().load(function);
        function.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<ProxyObject>(crate::gc_types::GcNullability::NonNullable)
                .heap_type,
        ));
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        let proxy_slot = schema.reserve_gc_local(function);
        let proxy = proxy_slot.initialize(
            value.cast_reference::<ProxyObject>(schema, function),
            function,
        );
        let capability = schema.reserve_i32_local(function);
        schema
            .struct_type::<ProxyObject>()
            .field(ProxyObjectSchema::CALL_CAPABILITY)
            .read(&proxy, schema, function)
            .store(capability, function);
        capability.load(function);
        function.instruction(&Instruction::I32Const(
            crate::gc_types::GcI32Constant::encode(ProxyCallCapability::ObjectOnly),
        ));
        function.instruction(&Instruction::I32Ne);
        schema.release_i32_local(capability, function);
        proxy.clear(function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
    }

    pub(crate) fn compile_string_concat_payload(
        &mut self,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.uses_heap {
            return self.compile_coercive_add_to_locals(lhs, rhs, output, function);
        }
        let string_only = scriptw_ir::KindSet::from_kind(ValueKind::String);
        let is_proven_string = |expr: &TypedExpr| {
            expr.kind == ValueKind::String && expr.possible_kinds.is_subset_of(string_only)
        };
        if !is_proven_string(lhs) {
            return self.compile_coercive_add_to_locals(lhs, rhs, output, function);
        }
        // Route `(non_proven_string + str) + rhs` through `StringAddSite::Chain`
        // so `user + ":" + Math.floor(...)` fuses into `StringConcatTwoStringsNumber`
        // (one allocation, one R call) while preserving exact evaluation order.
        if !self.compact_source_operations()
            && !matches!(
                &rhs.expr,
                ExprIr::SpecOperation {
                    operation: scriptw_ir::SpecOperationIr::ToString,
                    ..
                }
            )
        {
            if let ExprIr::StringConcat {
                lhs: inner_lhs,
                rhs: inner_rhs,
            } = &lhs.expr
            {
                if !is_proven_string(inner_lhs)
                    && !matches!(
                        &inner_rhs.expr,
                        ExprIr::SpecOperation {
                            operation: scriptw_ir::SpecOperationIr::ToString,
                            ..
                        }
                    )
                {
                    return self.compile_coercive_add_to_locals(lhs, rhs, output, function);
                }
            }
        }

        // Flatten left-associative `ExprIr::StringConcat` chains whose intermediate
        // left operands are proven `String`, so long template/concat chains reuse
        // one accumulator and one set of call temporaries instead of O(depth) locals.
        let mut parts: Vec<&TypedExpr> = Vec::new();
        let mut head: &TypedExpr = lhs;
        parts.push(rhs);
        while let ExprIr::StringConcat {
            lhs: inner_lhs,
            rhs: inner_rhs,
        } = &head.expr
        {
            if !is_proven_string(inner_lhs) {
                break;
            }
            parts.push(inner_rhs);
            head = inner_lhs;
        }
        parts.reverse();
        parts.retain(|part| !matches!(&part.expr, ExprIr::String(text) if text.is_empty()));

        let mut tail = parts.as_slice();
        if matches!(&head.expr, ExprIr::String(text) if text.is_empty()) {
            match tail.split_first() {
                None => return self.compile_expr_to_value(head, output, function),
                Some((first, rest)) if is_proven_string(first) => {
                    head = first;
                    tail = rest;
                }
                Some(_) => {}
            }
        }
        if tail.is_empty() {
            return self.compile_expr_to_value(head, output, function);
        }

        fn append_operand<'e>(
            part: &'e TypedExpr,
            string_only: scriptw_ir::KindSet,
        ) -> Option<&'e TypedExpr> {
            let proven_string =
                part.kind == ValueKind::String && part.possible_kinds.is_subset_of(string_only);
            match &part.expr {
                ExprIr::SpecOperation {
                    operation: scriptw_ir::SpecOperationIr::ToString,
                    operands,
                } => match operands.as_slice() {
                    [inner] => Some(inner),
                    _ => None,
                },
                _ if !proven_string => Some(part),
                _ => None,
            }
        }

        let schema = self.runtime_schema();
        let helper_base = self.runtime_helper_base()?;
        let mut prefix = match &head.expr {
            ExprIr::String(text) => schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(text, function)?,
                function,
            ),
            _ => {
                self.compile_expr_to_value(head, output, function)?;
                let prefix = schema.reserve_gc_local(function).initialize(
                    output.cast_reference::<StringValue>(schema, function),
                    function,
                );
                output.reference().clear(function);
                prefix
            }
        };
        let realm = self.emit_string_concat_realm(function);
        let right = schema.reserve_value_local(function);
        let step_value = schema.reserve_value_local(function);
        let mut index = 0usize;
        while index < tail.len() {
            let part = tail[index];
            let append = append_operand(part, string_only);
            let mut step = 1usize;
            if let Some(value) = append {
                self.compile_expr_to_value(value, &right, function)?;
                self.emit_call_value_helper_or_propagate(
                    crate::runtime_helpers::StringAppendValueArguments::new(
                        &prefix,
                        &right,
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    &step_value,
                    function,
                )?;
                right.reference().clear(function);
            } else if !self.compact_source_operations()
                && index + 1 < tail.len()
                && append_operand(tail[index + 1], string_only).is_some()
            {
                let next_value =
                    append_operand(tail[index + 1], string_only).expect("checked above");
                step = 2;
                let string = if let ExprIr::String(text) = &part.expr {
                    self.emit_interned_string_reference(text, function)?
                } else {
                    self.compile_expr_to_value(part, &right, function)?;
                    let string = right.cast_reference::<StringValue>(schema, function);
                    right.reference().clear(function);
                    string
                };
                let suffix = schema
                    .reserve_gc_local(function)
                    .initialize(string, function);
                // Preserve exact evaluation order: `(prefix + suffix)` overflows
                // before evaluating `next_value`.
                let prefix_len = schema.reserve_i64_local(function);
                let suffix_len = schema.reserve_i64_local(function);
                self.emit_native_gc_string_length(&prefix, prefix_len, function);
                self.emit_native_gc_string_length(&suffix, suffix_len, function);
                prefix_len.load(function);
                suffix_len.load(function);
                function.instruction(&Instruction::I64Add);
                function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
                function.instruction(&Instruction::I64GtU);
                schema.release_i64_local(suffix_len, function);
                schema.release_i64_local(prefix_len, function);
                self.open_frame(ControlFrameKind::If, function);
                let err = schema.reserve_completion(function);
                self.emit_throw_runtime_error(
                    scriptw_ir::NativeErrorKind::RangeError,
                    crate::RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                    &err,
                    function,
                )?;
                self.completion().copy_from(&err, function);
                err.clear(function);
                self.emit_propagate_current_throw(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);

                self.compile_expr_to_value(next_value, &right, function)?;
                right.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, function);
                let fused = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize(
                        schema.helper_reference_on_stack(schema.call_helper(
                            crate::runtime_helpers::StringConcatTwoStringsNumberArguments::new(
                                &prefix,
                                &suffix,
                                right.scalar(),
                            ),
                            helper_base,
                            function,
                        )),
                        function,
                    );
                fused.load(schema, function).is_null(function);
                self.open_frame(ControlFrameKind::If, function);
                let err = schema.reserve_completion(function);
                self.emit_throw_runtime_error(
                    scriptw_ir::NativeErrorKind::RangeError,
                    crate::RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                    &err,
                    function,
                )?;
                self.completion().copy_from(&err, function);
                err.clear(function);
                self.emit_propagate_current_throw(function);
                function.instruction(&Instruction::Else);
                let fused_non_null = schema.reserve_gc_local(function).initialize(
                    fused.load(schema, function).require_non_null(function),
                    function,
                );
                step_value.set_reference(&fused_non_null, schema, function);
                fused_non_null.clear(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                fused.clear(function);
                function.instruction(&Instruction::Else);
                self.emit_call_value_helper_or_propagate(
                    crate::runtime_helpers::StringConcatCheckedArguments::new(
                        &prefix, &suffix, &realm,
                    ),
                    &step_value,
                    function,
                )?;
                let mid = schema.reserve_gc_local(function).initialize(
                    step_value.cast_reference::<StringValue>(schema, function),
                    function,
                );
                step_value.reference().clear(function);
                self.emit_call_value_helper_or_propagate(
                    crate::runtime_helpers::StringAppendValueArguments::new(
                        &mid,
                        &right,
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    &step_value,
                    function,
                )?;
                mid.clear_null(schema, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);

                right.reference().clear(function);
                suffix.clear_null(schema, function);
            } else {
                let string = if let ExprIr::String(text) = &part.expr {
                    self.emit_interned_string_reference(text, function)?
                } else {
                    self.compile_expr_to_value(part, &right, function)?;
                    let string = right.cast_reference::<StringValue>(schema, function);
                    right.reference().clear(function);
                    string
                };
                let suffix = schema
                    .reserve_gc_local(function)
                    .initialize(string, function);
                self.emit_call_value_helper_or_propagate(
                    crate::runtime_helpers::StringConcatCheckedArguments::new(
                        &prefix, &suffix, &realm,
                    ),
                    &step_value,
                    function,
                )?;
                suffix.clear_null(schema, function);
            }
            prefix.clear_null(schema, function);
            index += step;
            if index == tail.len() {
                output.copy_from(&step_value, function);
                break;
            }
            prefix = schema.reserve_gc_local(function).initialize(
                step_value.cast_reference::<StringValue>(schema, function),
                function,
            );
            step_value.reference().clear(function);
        }
        step_value.clear(function);
        right.clear(function);
        realm.clear(function);
        Ok(())
    }

    fn emit_string_concat_realm(
        &mut self,
        function: &mut Function,
    ) -> GcLocal<crate::gc_types::RealmRecord> {
        if self.is_main() {
            self.load_current_realm(function)
        } else {
            self.emit_execution_realm(function)
        }
    }

    pub(crate) fn compile_add_expression(
        &mut self,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // Keep the fused three-string chain and the empty-string identity.
        // For a nonempty literal one operand is already a primitive String.
        let prefix = matches!(&lhs.expr, ExprIr::String(text) if !text.is_empty());
        let suffix = matches!(&rhs.expr, ExprIr::String(text) if !text.is_empty());
        if (!prefix && !suffix)
            || matches!(
                &lhs.expr,
                ExprIr::CoerciveAdd { .. } | ExprIr::StringConcat { .. }
            )
        {
            return self.compile_coercive_add_to_locals(lhs, rhs, output, function);
        }
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        self.compile_expr_to_value(lhs, &left, function)?;
        self.compile_expr_to_value(rhs, &right, function)?;
        let realm = self.emit_string_concat_realm(function);
        if prefix {
            // ToPrimitive is the identity for every primitive. The append
            // helper also fuses Number formatting into the result allocation.
            self.emit_is_primitive_tag_i32(right.tag(), function);
            self.open_frame(ControlFrameKind::If, function);
            let text = schema.reserve_gc_local(function).initialize(
                left.cast_reference::<StringValue>(schema, function),
                function,
            );
            self.emit_call_value_helper_or_propagate(
                crate::runtime_helpers::StringAppendValueArguments::new(
                    &text,
                    &right,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                output,
                function,
            )?;
            text.clear(function);
            function.instruction(&Instruction::Else);
        }
        // Object operands need ToPrimitive(default) before either ToString.
        self.emit_call_value_helper_or_propagate(
            crate::runtime_helpers::CoerciveAddArguments::new(
                &left,
                &right,
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            output,
            function,
        )?;
        if prefix {
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        right.clear(function);
        left.clear(function);
        realm.clear(function);
        Ok(())
    }

    pub(crate) fn emit_value_to_string_payload(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.outline_value_to_string {
            // ToString of a String is the String itself.
            input.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            result.set_normal(input, function);
            function.instruction(&Instruction::Else);
            schema.call_value_helper_catching(
                crate::runtime_helpers::ValueToStringArguments::new(
                    input,
                    self.current_environment(),
                    self.current_program(),
                ),
                result,
                self.runtime_helper_base()?,
                function,
            );
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            return Ok(());
        }
        let primitive = schema.reserve_completion(function);
        self.emit_tagged_to_primitive_locals_pending(
            ToPrimitiveHint::String,
            input,
            &primitive,
            function,
        )?;
        result.copy_from(&primitive, function);
        primitive.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_primitive_to_string_completion(primitive.value(), result, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        primitive.clear(function);
        Ok(())
    }

    fn emit_primitive_to_string_completion(
        &mut self,
        input: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        value.copy_from(input, function);
        result.initialize(function);
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(&value, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        for (tag, spelling) in [
            (WasmRuntimeValueTag::Undefined, "undefined"),
            (WasmRuntimeValueTag::Null, "null"),
        ] {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(tag as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            let string = schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(spelling, function)?,
                function,
            );
            result.value().set_reference(&string, schema, function);
            result.set_normal(result.value(), function);
            string.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        value.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let false_string = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("false", function)?,
            function,
        );
        result
            .value()
            .set_reference(&false_string, schema, function);
        false_string.clear(function);
        function.instruction(&Instruction::Else);
        let true_string = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("true", function)?,
            function,
        );
        result.value().set_reference(&true_string, schema, function);
        true_string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        result.set_normal(result.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_to_string_payload(value.scalar(), function)?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        if self.has_bigint() {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            // Of the types a value can have, BigInt is the unusual one.
            function.rarely_reached();
            let bigint = schema.reserve_gc_local(function).initialize(
                value.cast_reference::<BigIntValue>(schema, function),
                function,
            );
            let string = schema.reserve_gc_local(function).initialize(
                self.emit_bigint_value_to_string_payload(&bigint, function)?,
                function,
            );
            result.value().set_reference(&string, schema, function);
            result.set_normal(result.value(), function);
            string.clear(function);
            bigint.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_CONVERT_A_SYMBOL_VALUE_TO_A_STRING,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        value.clear(function);
        Ok(())
    }

    pub(crate) fn emit_bigint_to_radix_string_payload(
        &mut self,
        input: &ValueLocals,
        radix: crate::gc_types::I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let bigint = schema.reserve_gc_local(function).initialize(
            input.cast_reference::<BigIntValue>(schema, function),
            function,
        );
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_gc_bigint_radix_string(&bigint, radix, function)?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        bigint.clear(function);
        Ok(())
    }
    pub(crate) fn emit_bigint_value_to_string_payload(
        &mut self,
        bigint: &GcLocal<BigIntValue>,
        function: &mut Function,
    ) -> Result<crate::gc_types::GcStackReference<StringValue>, EmitError> {
        let schema = self.runtime_schema();
        let radix = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(10));
        radix.store(function);
        let result = self.emit_gc_bigint_radix_string(bigint, radix, function)?;
        schema.release_i64_local(radix, function);
        Ok(result)
    }

    /// Repeated division works on a private construction buffer. Published
    /// BigInt limbs stay immutable, unsigned, and canonical throughout. Each
    /// division takes one chunk of several digits (nine for radix 10), so a
    /// conversion is about nine times cheaper than one division per digit.
    fn emit_gc_bigint_radix_string(
        &mut self,
        bigint: &GcLocal<BigIntValue>,
        radix: crate::gc_types::I64Local,
        function: &mut Function,
    ) -> Result<crate::gc_types::GcStackReference<StringValue>, EmitError> {
        let schema = self.runtime_schema();
        let output = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("0", function)?,
            function,
        );
        let limbs = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<BigIntValue>()
                .field(BigIntValueSchema::LIMBS)
                .read(bigint, schema, function)
                .reference(),
            function,
        );
        let size = schema.reserve_i32_local(function);
        let active = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let length = schema.reserve_i32_local(function);
        let negative = schema.reserve_i32_local(function);
        let digits = schema.reserve_i64_local(function);
        let limb = schema.reserve_i64_local(function);
        let remainder = schema.reserve_i64_local(function);
        let unit = schema.reserve_i32_local(function);
        let chunk = schema.reserve_i64_local(function);
        let chunk_digits = schema.reserve_i64_local(function);
        let written = schema.reserve_i64_local(function);
        let digit = schema.reserve_i64_local(function);
        schema
            .array_type::<BigIntLimbArray>()
            .length(&limbs, schema, function);
        size.store(function);
        schema
            .struct_type::<BigIntValue>()
            .field(BigIntValueSchema::NEGATIVE)
            .read(bigint, schema, function)
            .store(negative, function);
        size.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        radix.load(function);
        function.instruction(&Instruction::I64Const(2));
        function.instruction(&Instruction::I64LtU);
        radix.load(function);
        function.instruction(&Instruction::I64Const(36));
        function.instruction(&Instruction::I64GtU);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        let work = crate::gc_types::BigIntConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            size,
            function,
        );
        self.emit_copy_bigint_formatting_limbs(&limbs, &work, size, index, limb, function);
        // chunk = radix^chunk_digits, the largest power of the radix that is
        // at most 2^32, so one division of the working limbs by `chunk`
        // yields `chunk_digits` digits: a conversion costs about
        // digits / chunk_digits passes over the limbs, not one per digit.
        radix.load(function);
        chunk.store(function);
        function.instruction(&Instruction::I64Const(1));
        chunk_digits.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        chunk.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64Mul);
        function.instruction(&Instruction::I64Const(1 << 32));
        function.instruction(&Instruction::I64GtU);
        function.instruction(&Instruction::BrIf(1));
        chunk.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64Mul);
        chunk.store(function);
        chunk_digits.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        chunk_digits.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        size.load(function);
        active.store(function);
        function.instruction(&Instruction::I64Const(0));
        digits.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        active.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        self.emit_bigint_formatting_division(&work, chunk, active, remainder, function);
        active.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        // A lower chunk: all of its digits, leading zeros included.
        digits.load(function);
        chunk_digits.load(function);
        function.instruction(&Instruction::I64Add);
        digits.store(function);
        function.instruction(&Instruction::Else);
        // The most significant chunk, non-zero: only its own digits.
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        digits.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digits.store(function);
        remainder.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64DivU);
        remainder.store(function);
        remainder.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::BrIf(1));
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        digits.load(function);
        negative.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Add);
        digits.store(function);
        // Unreachable: `MAX_BIGINT_BITS` keeps every radix form, radix 2
        // with its sign included, within the String limit.
        digits.load(function);
        function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        digits.load(function);
        function.instruction(&Instruction::I32WrapI64);
        length.store(function);
        let string = crate::gc_types::Latin1StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            length,
            function,
        );
        self.emit_copy_bigint_formatting_limbs(&limbs, &work, size, index, limb, function);
        size.load(function);
        active.store(function);
        length.load(function);
        index.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        active.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        self.emit_bigint_formatting_division(&work, chunk, active, remainder, function);
        // A lower chunk writes exactly `chunk_digits` digits; the most
        // significant one stops after its last non-zero digit.
        chunk_digits.load(function);
        written.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        index.store(function);
        remainder.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64RemU);
        digit.store(function);
        digit.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        digit.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32Const(i32::from(b'0')));
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::Else);
        digit.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32Const(i32::from(b'a') - 10));
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::End);
        unit.store(function);
        string.write(index, unit, schema, function);
        remainder.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64DivU);
        remainder.store(function);
        written.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Sub);
        written.store(function);
        active.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        written.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::BrIf(2));
        function.instruction(&Instruction::Else);
        remainder.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::BrIf(2));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        negative.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        function.instruction(&Instruction::I32Const(i32::from(b'-')));
        unit.store(function);
        string.write(index, unit, schema, function);
        function.instruction(&Instruction::End);
        output.replace(string.publish(schema, function), function);
        work.clear(function);
        function.instruction(&Instruction::End);
        schema.release_i64_local(digit, function);
        schema.release_i64_local(written, function);
        schema.release_i64_local(chunk_digits, function);
        schema.release_i64_local(chunk, function);
        schema.release_i32_local(unit, function);
        schema.release_i64_local(remainder, function);
        schema.release_i64_local(limb, function);
        schema.release_i64_local(digits, function);
        schema.release_i32_local(negative, function);
        schema.release_i32_local(length, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(active, function);
        schema.release_i32_local(size, function);
        limbs.clear(function);
        let result = output.load(schema, function);
        output.clear(function);
        Ok(result)
    }

    fn emit_copy_bigint_formatting_limbs(
        &self,
        source: &GcLocal<BigIntLimbArray>,
        target: &crate::gc_types::BigIntConstruction,
        size: I32Local,
        index: I32Local,
        limb: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index.load(function);
        size.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        schema
            .array_type::<BigIntLimbArray>()
            .read(source, index, schema, function)
            .store_i64(limb, function);
        target.write(index, limb, schema, function);
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        index.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
    }

    fn emit_bigint_formatting_division(
        &self,
        work: &crate::gc_types::BigIntConstruction,
        radix: crate::gc_types::I64Local,
        active: I32Local,
        remainder: crate::gc_types::I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let index = schema.reserve_i32_local(function);
        let limb = schema.reserve_i64_local(function);
        let quotient = schema.reserve_i64_local(function);
        let combined = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(0));
        remainder.store(function);
        active.load(function);
        index.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        index.store(function);
        work.read(index, limb, schema, function);
        remainder.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64Shl);
        limb.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64ShrU);
        function.instruction(&Instruction::I64Or);
        combined.store(function);
        combined.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64DivU);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64Shl);
        quotient.store(function);
        combined.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64RemU);
        remainder.store(function);
        remainder.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64Shl);
        limb.load(function);
        function.instruction(&Instruction::I64Const(0xffff_ffff));
        function.instruction(&Instruction::I64And);
        function.instruction(&Instruction::I64Or);
        combined.store(function);
        quotient.load(function);
        combined.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64DivU);
        function.instruction(&Instruction::I64Or);
        quotient.store(function);
        combined.load(function);
        radix.load(function);
        function.instruction(&Instruction::I64RemU);
        remainder.store(function);
        work.write(index, quotient, schema, function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        active.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        active.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        index.store(function);
        work.read(index, limb, schema, function);
        limb.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::BrIf(1));
        index.load(function);
        active.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i64_local(combined, function);
        schema.release_i64_local(quotient, function);
        schema.release_i64_local(limb, function);
        schema.release_i32_local(index, function);
    }

    pub(crate) fn emit_number_to_string_with_radix_result(
        &mut self,
        number: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let argument = schema.reserve_value_local(function);
        let radix = schema.reserve_i64_local(function);
        self.emit_builtin_arg_to_value(0, &argument, function);
        function.instruction(&Instruction::I64Const(10));
        radix.store(function);
        result.initialize(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        argument.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_integer_argument(&argument, radix, result, function)?;
        self.emit_spec_operation_abrupt_exit(result, exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_number_format_range_or_throw(
            radix,
            2,
            36,
            RuntimeErrorMessage::NUMBER_PROTOTYPE_TOSTRING_RADIX_OUT_OF_RANGE,
            result,
            exit,
            function,
        )?;
        radix.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_default_string(number, result, function)?;
        function.instruction(&Instruction::Else);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_to_radix_string_payload(number, radix, function)?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(radix, function);
        argument.clear(function);
        Ok(())
    }

    pub(crate) fn emit_number_to_fixed_payload(
        &mut self,
        number: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let argument = schema.reserve_value_local(function);
        let digits = schema.reserve_i64_local(function);
        self.emit_builtin_arg_to_value(0, &argument, function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        self.emit_number_format_integer_argument(&argument, digits, result, function)?;
        self.emit_spec_operation_abrupt_exit(result, exit, function);
        self.emit_number_format_range_or_throw(
            digits,
            0,
            100,
            RuntimeErrorMessage::NUMBER_PROTOTYPE_TOFIXED_FRACTION_DIGITS_OUT_OF_RANGE,
            result,
            exit,
            function,
        )?;
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        number.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Abs);
        function.instruction(&Instruction::F64Const(Ieee64::from(1e21)));
        function.instruction(&Instruction::F64Ge);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_default_string(number, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_decimal_format_payload(
                number,
                number_to_string::NumberDecimalFormat::Fixed {
                    fraction_digits_local: digits,
                },
                function,
            )?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(digits, function);
        argument.clear(function);
        Ok(())
    }

    pub(crate) fn emit_number_to_exponential_payload(
        &mut self,
        number: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let argument = schema.reserve_value_local(function);
        let digits = schema.reserve_i64_local(function);
        let present = schema.reserve_i32_local(function);
        self.emit_builtin_arg_to_value(0, &argument, function);
        argument.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        present.store(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        self.emit_number_format_integer_argument(&argument, digits, result, function)?;
        self.emit_spec_operation_abrupt_exit(result, exit, function);
        self.emit_number_format_non_finite_i32(number, function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_default_string(number, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        present.load(function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_range_or_throw(
            digits,
            0,
            100,
            RuntimeErrorMessage::NUMBER_PROTOTYPE_TOEXPONENTIAL_FRACTION_DIGITS_OUT_OF_RANGE,
            result,
            exit,
            function,
        )?;
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_decimal_format_payload(
                number,
                number_to_string::NumberDecimalFormat::Exponential(
                    number_to_string::NumberExponentialFormat::FractionDigits {
                        fraction_digits_local: digits,
                    },
                ),
                function,
            )?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        function.instruction(&Instruction::Else);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_decimal_format_payload(
                number,
                number_to_string::NumberDecimalFormat::Exponential(
                    number_to_string::NumberExponentialFormat::Shortest,
                ),
                function,
            )?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(present, function);
        schema.release_i64_local(digits, function);
        argument.clear(function);
        Ok(())
    }

    pub(crate) fn emit_number_to_precision_payload(
        &mut self,
        number: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let argument = schema.reserve_value_local(function);
        let digits = schema.reserve_i64_local(function);
        self.emit_builtin_arg_to_value(0, &argument, function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        argument.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_default_string(number, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_number_format_integer_argument(&argument, digits, result, function)?;
        self.emit_spec_operation_abrupt_exit(result, exit, function);
        self.emit_number_format_non_finite_i32(number, function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_number_format_default_string(number, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_number_format_range_or_throw(
            digits,
            1,
            100,
            RuntimeErrorMessage::NUMBER_PROTOTYPE_TOPRECISION_PRECISION_OUT_OF_RANGE,
            result,
            exit,
            function,
        )?;
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_decimal_format_payload(
                number,
                number_to_string::NumberDecimalFormat::Precision {
                    significant_digits_local: digits,
                },
                function,
            )?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(digits, function);
        argument.clear(function);
        Ok(())
    }

    fn emit_number_format_integer_argument(
        &mut self,
        input: &ValueLocals,
        integer: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_to_number_payload(input, result, function)?;
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_to_integer_or_infinity_number_payload_from_number_payload(
            result.value().scalar(),
            integer,
            function,
        );
        integer.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncSatF64S);
        integer.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }
    fn emit_number_format_non_finite_i32(&self, number: I64Local, function: &mut Function) {
        number.load(function);
        function.instruction(&Instruction::I64Const(i64::MAX));
        function.instruction(&Instruction::I64And);
        function.instruction(&Instruction::I64Const(0x7ff0_0000_0000_0000));
        function.instruction(&Instruction::I64GeU);
    }
    fn emit_number_format_default_string(
        &mut self,
        number: I64Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_number_to_string_payload(number, function)?,
            function,
        );
        result.value().set_reference(&string, schema, function);
        result.set_normal(result.value(), function);
        string.clear(function);
        Ok(())
    }
    fn emit_number_format_range_or_throw(
        &mut self,
        digits: I64Local,
        minimum: i64,
        maximum: i64,
        message: RuntimeErrorMessage,
        result: &CompletionLocals,
        exit: crate::emit::ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        digits.load(function);
        function.instruction(&Instruction::I64Const(minimum));
        function.instruction(&Instruction::I64LtS);
        digits.load(function);
        function.instruction(&Instruction::I64Const(maximum));
        function.instruction(&Instruction::I64GtS);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(NativeErrorKind::RangeError, message, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_number_to_radix_string_payload(
        &mut self,
        payload_local: I64Local,
        radix_local: I64Local,
        function: &mut Function,
    ) -> Result<crate::gc_types::GcStackReference<StringValue>, EmitError> {
        let schema = self.runtime_schema();
        let output_local = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference("0", function)?,
            function,
        );
        let sign_local = schema.reserve_i64_local(function);
        let abs_local = schema.reserve_i64_local(function);
        let int_f_local = schema.reserve_i64_local(function);
        let frac_f_local = schema.reserve_i64_local(function);
        let int_u_local = schema.reserve_i64_local(function);
        let fits_u64_local = schema.reserve_i64_local(function);
        let int_digits_local = schema.reserve_i64_local(function);
        let frac_digits_local = schema.reserve_i64_local(function);
        let total_len_local = schema.reserve_i64_local(function);
        let dst_offset_local = number_to_string::FormattingBuffer::empty(schema, function);
        let digit_start_local = schema.reserve_i64_local(function);
        let frac_start_local = schema.reserve_i64_local(function);

        payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Ne);
        function.instruction(&Instruction::If(BlockType::Empty));
        output_local.replace(
            self.emit_interned_string_reference("NaN", function)?,
            function,
        );
        function.instruction(&Instruction::Else);
        payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Abs);
        function.instruction(&Instruction::I64ReinterpretF64);
        abs_local.store(function);
        abs_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        function.instruction(&Instruction::F64Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::If(BlockType::Empty));
        output_local.replace(
            self.emit_interned_string_reference("-Infinity", function)?,
            function,
        );
        function.instruction(&Instruction::Else);
        output_local.replace(
            self.emit_interned_string_reference("Infinity", function)?,
            function,
        );
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        payload_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::I64ExtendI32U);
        sign_local.store(function);

        // int_f = trunc(abs); frac_f = abs - int_f (in [0, 1)). Below 2^63
        // the saturating i64 truncation converted back is trunc; from there
        // abs is already integral. No rounding operator (a host call on the
        // baseline target) is needed.
        abs_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncSatF64S);
        function.instruction(&Instruction::F64ConvertI64S);
        abs_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        abs_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(
            9_223_372_036_854_775_808.0,
        )));
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::Select);
        function.instruction(&Instruction::I64ReinterpretF64);
        int_f_local.store(function);
        abs_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        int_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Sub);
        function.instruction(&Instruction::I64ReinterpretF64);
        frac_f_local.store(function);

        // `i64.trunc_f64_u` traps outside [0, 2^64); values at or beyond that
        // (e.g. 1e21) must not reach it, so branch to a bounded
        // floating-point digit walk instead of trapping.
        int_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(18446744073709551616.0)));
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::I64ExtendI32U);
        fits_u64_local.store(function);

        fits_u64_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::If(BlockType::Empty));
        int_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncF64U);
        int_u_local.store(function);
        self.emit_count_radix_digits_u64(int_u_local, radix_local, int_digits_local, function);
        function.instruction(&Instruction::Else);
        self.emit_count_radix_digits_f64_bounded(
            int_f_local,
            radix_local,
            int_digits_local,
            function,
        );
        function.instruction(&Instruction::End);

        self.emit_count_radix_fraction_digits(
            frac_f_local,
            radix_local,
            frac_digits_local,
            function,
        );

        sign_local.load(function);
        int_digits_local.load(function);
        function.instruction(&Instruction::I64Add);
        frac_digits_local.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::Else);
        frac_digits_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::I64Add);
        total_len_local.store(function);
        dst_offset_local.resize(total_len_local, schema, function);
        function.instruction(&Instruction::I64Const(0));
        digit_start_local.store(function);
        sign_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.store_ascii_byte_i64(&dst_offset_local, digit_start_local, b'-', function);
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digit_start_local.store(function);
        function.instruction(&Instruction::End);

        fits_u64_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.emit_write_radix_u64(
            int_u_local,
            radix_local,
            digit_start_local,
            int_digits_local,
            &dst_offset_local,
            function,
        );
        function.instruction(&Instruction::Else);
        self.emit_write_radix_f64_bounded(
            int_f_local,
            radix_local,
            digit_start_local,
            int_digits_local,
            &dst_offset_local,
            function,
        );
        function.instruction(&Instruction::End);

        digit_start_local.load(function);
        int_digits_local.load(function);
        function.instruction(&Instruction::I64Add);
        frac_start_local.store(function);
        frac_digits_local.load(function);
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::I64GtS);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.store_ascii_byte_i64(&dst_offset_local, frac_start_local, b'.', function);
        frac_start_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        frac_start_local.store(function);
        self.emit_write_radix_fraction_digits(
            frac_f_local,
            radix_local,
            frac_start_local,
            frac_digits_local,
            &dst_offset_local,
            function,
        );
        function.instruction(&Instruction::End);

        output_local.replace(dst_offset_local.publish_string(schema, function), function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        let output = output_local.load(schema, function);

        schema.release_i64_local(frac_start_local, function);
        schema.release_i64_local(digit_start_local, function);
        dst_offset_local.clear(function);
        schema.release_i64_local(total_len_local, function);
        schema.release_i64_local(frac_digits_local, function);
        schema.release_i64_local(int_digits_local, function);
        schema.release_i64_local(fits_u64_local, function);
        schema.release_i64_local(int_u_local, function);
        schema.release_i64_local(frac_f_local, function);
        schema.release_i64_local(int_f_local, function);
        schema.release_i64_local(abs_local, function);
        schema.release_i64_local(sign_local, function);
        output_local.clear(function);
        Ok(output)
    }

    pub(crate) fn emit_count_decimal_digits_u64(
        &mut self,
        value_local: I64Local,
        digits_local: I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        value_local.load(function);
        temp_local.store(function);
        function.instruction(&Instruction::I64Const(1));
        digits_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        temp_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::BrIf(1));
        temp_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64DivU);
        temp_local.store(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digits_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn emit_count_radix_digits_u64(
        &mut self,
        value_local: I64Local,
        radix_local: I64Local,
        digits_local: I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        value_local.load(function);
        temp_local.store(function);
        function.instruction(&Instruction::I64Const(1));
        digits_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        temp_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::BrIf(1));
        temp_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64DivU);
        temp_local.store(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digits_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn emit_write_decimal_u64(
        &mut self,
        value_local: I64Local,
        start_offset_local: I64Local,
        digits_local: I64Local,
        output_buffer: &number_to_string::FormattingBuffer,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let index_local = schema.reserve_i64_local(function);
        let pos_local = schema.reserve_i64_local(function);
        let digit_local = schema.reserve_i64_local(function);

        value_local.load(function);
        temp_local.store(function);
        start_offset_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Add);
        pos_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        index_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        pos_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Sub);
        pos_local.store(function);
        temp_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64RemU);
        digit_local.store(function);
        pos_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::I32WrapI64);
        output_buffer.write_from_stack(schema, function);
        temp_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64DivU);
        temp_local.store(function);
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(digit_local, function);
        schema.release_i64_local(pos_local, function);
        schema.release_i64_local(index_local, function);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn emit_write_radix_u64(
        &mut self,
        value_local: I64Local,
        radix_local: I64Local,
        start_offset_local: I64Local,
        digits_local: I64Local,
        output_buffer: &number_to_string::FormattingBuffer,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let index_local = schema.reserve_i64_local(function);
        let pos_local = schema.reserve_i64_local(function);
        let digit_local = schema.reserve_i64_local(function);
        let char_local = schema.reserve_i64_local(function);

        value_local.load(function);
        temp_local.store(function);
        start_offset_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Add);
        pos_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        index_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        pos_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Sub);
        pos_local.store(function);
        temp_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64RemU);
        digit_local.store(function);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::Else);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const((b'a' - 10) as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::End);
        char_local.store(function);
        pos_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        char_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        output_buffer.write_from_stack(schema, function);
        temp_local.load(function);
        radix_local.load(function);
        function.instruction(&Instruction::I64DivU);
        temp_local.store(function);
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(char_local, function);
        schema.release_i64_local(digit_local, function);
        schema.release_i64_local(pos_local, function);
        schema.release_i64_local(index_local, function);
        schema.release_i64_local(temp_local, function);
    }

    // Bounded, floating-point-based counterparts of `emit_count_radix_digits_u64`
    // / `emit_write_radix_u64` for integer magnitudes that do not fit in a u64
    // (so `i64.trunc_f64_u` would trap). Digit extraction stays in the f64
    // domain the whole time (never truncates the magnitude itself into an
    // integer type), so it can never trap; only the final small remainder
    // (always in `[0, radix)`) is ever truncated to i64. For power-of-two
    // radixes (2, 8, 16, 32) every division/multiplication by the radix is
    // exact in IEEE 754, so the produced digits are exact. For other radixes
    // at magnitudes this large, digits beyond the double's ~53 bits of
    // precision are not fully significant regardless of algorithm (the
    // double itself does not carry that information); the loop is bounded so
    // it always terminates instead of hanging or trapping.
    const MAX_RADIX_BIG_INTEGER_DIGITS: i64 = 1100;
    const MAX_RADIX_FRACTION_DIGITS: i64 = 1100;

    pub(crate) fn emit_count_radix_digits_f64_bounded(
        &mut self,
        value_local: I64Local,
        radix_local: I64Local,
        digits_local: I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let radix_f_local = schema.reserve_i64_local(function);

        radix_local.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_f_local.store(function);

        value_local.load(function);
        temp_local.store(function);
        function.instruction(&Instruction::I64Const(1));
        digits_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Lt);
        function.instruction(&Instruction::BrIf(1));
        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Div);
        function.instruction(&Instruction::F64Floor);
        function.instruction(&Instruction::I64ReinterpretF64);
        temp_local.store(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digits_local.store(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Const(Self::MAX_RADIX_BIG_INTEGER_DIGITS));
        function.instruction(&Instruction::I64GeS);
        function.instruction(&Instruction::BrIf(1));
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(radix_f_local, function);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn emit_write_radix_f64_bounded(
        &mut self,
        value_local: I64Local,
        radix_local: I64Local,
        start_offset_local: I64Local,
        digits_local: I64Local,
        output_buffer: &number_to_string::FormattingBuffer,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let radix_f_local = schema.reserve_i64_local(function);
        let index_local = schema.reserve_i64_local(function);
        let pos_local = schema.reserve_i64_local(function);
        let quotient_local = schema.reserve_i64_local(function);
        let digit_local = schema.reserve_i64_local(function);
        let char_local = schema.reserve_i64_local(function);

        radix_local.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_f_local.store(function);

        value_local.load(function);
        temp_local.store(function);
        start_offset_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64Add);
        pos_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        index_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        pos_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Sub);
        pos_local.store(function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Div);
        function.instruction(&Instruction::F64Floor);
        function.instruction(&Instruction::I64ReinterpretF64);
        quotient_local.store(function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        quotient_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Mul);
        function.instruction(&Instruction::F64Sub);
        // For non-power-of-two radixes at magnitudes far beyond exact double
        // precision (e.g. Number.MAX_VALUE), `quotient * radix_f` is itself
        // only accurate to ~1e-16 relative error, but `quotient` there can be
        // ~1e300+, so the *absolute* error can be enormous — nowhere near
        // "infinitesimally outside [0, radix_f)". `temp - quotient * radix_f`
        // can land far negative or far positive. `i64.trunc_f64_u` traps on
        // any input outside `[0, 2^64)`, so clamp both bounds defensively
        // before truncating: never let floating-point noise crash the VM
        // (the digit itself is already best-effort/inexact at this
        // magnitude for non-power-of-two radixes; clamping just guarantees
        // it stays a valid digit character instead of trapping).
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Max);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(1.0)));
        function.instruction(&Instruction::F64Sub);
        function.instruction(&Instruction::F64Min);
        function.instruction(&Instruction::I64TruncF64U);
        digit_local.store(function);

        digit_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::Else);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const((b'a' - 10) as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::End);
        char_local.store(function);
        pos_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        char_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        output_buffer.write_from_stack(schema, function);

        quotient_local.load(function);
        temp_local.store(function);
        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(char_local, function);
        schema.release_i64_local(digit_local, function);
        schema.release_i64_local(quotient_local, function);
        schema.release_i64_local(pos_local, function);
        schema.release_i64_local(index_local, function);
        schema.release_i64_local(radix_f_local, function);
        schema.release_i64_local(temp_local, function);
    }

    // Counts/writes the fractional digits of the Number::toString(radix)
    // representation. `frac_local` holds the f64 bit pattern of a value in
    // `[0, 1)` (`abs - trunc(abs)`). Bounded the same way as the integer
    // helpers above so a fraction that never exactly terminates in the
    // requested radix (e.g. any non-power-of-two radix applied to a value
    // whose exact binary fraction doesn't share the radix's prime factors)
    // still produces a finite string instead of looping forever.
    pub(crate) fn emit_count_radix_fraction_digits(
        &mut self,
        frac_local: I64Local,
        radix_local: I64Local,
        digits_local: I64Local,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let radix_f_local = schema.reserve_i64_local(function);
        let digit_f_local = schema.reserve_i64_local(function);

        radix_local.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_f_local.store(function);

        frac_local.load(function);
        temp_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        digits_local.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Le);
        function.instruction(&Instruction::BrIf(1));

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Mul);
        function.instruction(&Instruction::I64ReinterpretF64);
        temp_local.store(function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Floor);
        function.instruction(&Instruction::I64ReinterpretF64);
        digit_f_local.store(function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        digit_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Sub);
        function.instruction(&Instruction::I64ReinterpretF64);
        temp_local.store(function);

        digits_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        digits_local.store(function);

        digits_local.load(function);
        function.instruction(&Instruction::I64Const(Self::MAX_RADIX_FRACTION_DIGITS));
        function.instruction(&Instruction::I64GeS);
        function.instruction(&Instruction::BrIf(1));

        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(digit_f_local, function);
        schema.release_i64_local(radix_f_local, function);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn emit_write_radix_fraction_digits(
        &mut self,
        frac_local: I64Local,
        radix_local: I64Local,
        start_offset_local: I64Local,
        digits_local: I64Local,
        output_buffer: &number_to_string::FormattingBuffer,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp_local = schema.reserve_i64_local(function);
        let radix_f_local = schema.reserve_i64_local(function);
        let digit_f_local = schema.reserve_i64_local(function);
        let digit_local = schema.reserve_i64_local(function);
        let char_local = schema.reserve_i64_local(function);
        let pos_local = schema.reserve_i64_local(function);
        let index_local = schema.reserve_i64_local(function);

        radix_local.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        radix_f_local.store(function);

        frac_local.load(function);
        temp_local.store(function);
        start_offset_local.load(function);
        pos_local.store(function);
        function.instruction(&Instruction::I64Const(0));
        index_local.store(function);

        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index_local.load(function);
        digits_local.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        radix_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Mul);
        function.instruction(&Instruction::I64ReinterpretF64);
        temp_local.store(function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Floor);
        function.instruction(&Instruction::I64ReinterpretF64);
        digit_f_local.store(function);

        digit_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncF64U);
        digit_local.store(function);

        digit_local.load(function);
        function.instruction(&Instruction::I64Const(10));
        function.instruction(&Instruction::I64LtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
        digit_local.load(function);
        function.instruction(&Instruction::I64Const(b'0' as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::Else);
        digit_local.load(function);
        function.instruction(&Instruction::I64Const((b'a' - 10) as i64));
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::End);
        char_local.store(function);

        pos_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        char_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        output_buffer.write_from_stack(schema, function);

        temp_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        digit_f_local.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Sub);
        function.instruction(&Instruction::I64ReinterpretF64);
        temp_local.store(function);

        pos_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        pos_local.store(function);

        index_local.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index_local.store(function);

        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);

        schema.release_i64_local(index_local, function);
        schema.release_i64_local(pos_local, function);
        schema.release_i64_local(char_local, function);
        schema.release_i64_local(digit_local, function);
        schema.release_i64_local(digit_f_local, function);
        schema.release_i64_local(radix_f_local, function);
        schema.release_i64_local(temp_local, function);
    }

    pub(crate) fn store_ascii_byte_i64(
        &self,
        output_buffer: &number_to_string::FormattingBuffer,
        offset_local: I64Local,
        byte: u8,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        offset_local.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32Const(i32::from(byte)));
        output_buffer.write_from_stack(schema, function);
    }

    fn emit_decimal_sign(
        &self,
        sign: I64Local,
        buffer: &number_to_string::FormattingBuffer,
        number_start: I64Local,
        function: &mut Function,
    ) {
        sign.load(function);
        number_start.store(function);
        sign.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Else);
        let zero = self.runtime_schema().reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(0));
        zero.store(function);
        self.store_ascii_byte_i64(buffer, zero, b'-', function);
        self.runtime_schema().release_i64_local(zero, function);
        function.instruction(&Instruction::End);
    }

    fn emit_repeated_ascii(
        &self,
        buffer: &number_to_string::FormattingBuffer,
        start: I64Local,
        count: I64Local,
        byte: u8,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let index = schema.reserve_i64_local(function);
        let offset = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(0));
        index.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        index.load(function);
        count.load(function);
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(1));
        start.load(function);
        index.load(function);
        function.instruction(&Instruction::I64Add);
        offset.store(function);
        self.store_ascii_byte_i64(buffer, offset, byte, function);
        index.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        index.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i64_local(offset, function);
        schema.release_i64_local(index, function);
    }

    pub(crate) fn emit_string_search_argument_is_regexp_to_local(
        &mut self,
        input: &ValueLocals,
        output: I32Local,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        function.instruction(&Instruction::I32Const(0));
        output.store(function);
        result.initialize(function);
        self.emit_is_heap_object_like_tag_i32(input.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        let symbol = schema.reserve_gc_local(function).initialize(
            self.emit_well_known_symbol_reference(scriptw_ir::WellKnownSymbol::Match, function)?,
            function,
        );
        let key = PropertyKeyLocals::from_symbol(schema, &symbol, function);
        symbol.clear(function);
        let pending = schema.reserve_completion(function);
        schema
            .call_helper(
                crate::runtime_helpers::ObjectReadArguments::new(
                    input,
                    input,
                    &key,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(&pending, function);
        key.clear(function);
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.copy_from(&pending, function);
        function.instruction(&Instruction::Else);
        pending.value().tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        self.compile_truthy_tagged_i32(pending.value(), function)?;
        output.store(function);
        if self.has_regexp() {
            function.instruction(&Instruction::Else);
            input.reference().load(function);
            function.instruction(&Instruction::RefTestNonNull(
                schema
                    .reference_type::<crate::gc_types::RegExpObject>(
                        crate::gc_types::GcNullability::NonNullable,
                    )
                    .heap_type,
            ));
            output.store(function);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        pending.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        result.value().set_boolean(output, function);
        result.set_normal(result.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_string_payload_equality_i32(
        &self,
        left: &GcLocal<StringValue>,
        right: &GcLocal<StringValue>,
        function: &mut Function,
    ) {
        self.emit_string_payload_equality_i32_with_ascii_case_folding(left, right, None, function);
    }

    pub(crate) fn emit_string_payload_equality_i32_with_ascii_case_folding(
        &self,
        left: &GcLocal<StringValue>,
        right: &GcLocal<StringValue>,
        ascii_case_folding: Option<I32Local>,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let default_fold = ascii_case_folding
            .is_none()
            .then(|| schema.reserve_i32_local(function));
        let fold = ascii_case_folding
            .or(default_fold)
            .expect("folding operand is initialized");
        if default_fold.is_some() {
            function.instruction(&Instruction::I32Const(0));
            fold.store(function);
        }
        let result = schema.reserve_i32_local(function);
        if self.outline_string_equality {
            if let Some(base) = self.runtime_helper_base {
                if self.is_pruned_for_size() || self.compact_source_operations() {
                    schema
                        .call_helper(
                            crate::runtime_helpers::StringEqualityArguments::new(left, right, fold),
                            base,
                            function,
                        )
                        .store(result, function);
                } else {
                    // The same String object is equal, with or without ASCII case
                    // folding; everything else enters the outlined comparison,
                    // which rejects different lengths before reading code units.
                    // A body compiled from source rejects them here: Strings of
                    // different lengths are unequal with or without folding.
                    let _ = left.load(schema, function);
                    let _ = right.load(schema, function);
                    function.instruction(&Instruction::RefEq);
                    result.store(function);
                    result.load(function);
                    function.instruction(&Instruction::I32Eqz);
                    function.instruction(&Instruction::If(BlockType::Empty));
                    if self.is_source_body {
                        for string in [left, right] {
                            self.emit_string_length_i32(string, function);
                        }
                        function.instruction(&Instruction::I32Eq);
                        function.instruction(&Instruction::If(BlockType::Empty));
                    }
                    schema
                        .call_helper(
                            crate::runtime_helpers::StringEqualityArguments::new(left, right, fold),
                            base,
                            function,
                        )
                        .store(result, function);
                    if self.is_source_body {
                        function.instruction(&Instruction::End);
                    }
                    function.instruction(&Instruction::End);
                }
            } else {
                self.emit_gc_string_equality(left, right, fold, result, function);
            }
        } else {
            self.emit_gc_string_equality(left, right, fold, result, function);
        }
        result.load(function);
        schema.release_i32_local(result, function);
        if let Some(default_fold) = default_fold {
            schema.release_i32_local(default_fold, function);
        }
    }

    pub(crate) fn emit_gc_string_equality(
        &self,
        left: &GcLocal<StringValue>,
        right: &GcLocal<StringValue>,
        ascii_case_folding: I32Local,
        result: I32Local,
        function: &mut Function,
    ) {
        use crate::gc_types::{
            ByteArray, Latin1String, Latin1StringSchema, Utf16String, Utf16StringSchema,
        };
        let schema = self.runtime_schema();
        let byte_array = schema.array_type::<ByteArray>();
        let unit_array = schema.array_type::<CodeUnitArray>();

        let left_length = schema.reserve_i32_local(function);
        let right_length = schema.reserve_i32_local(function);
        let left_offset = schema.reserve_i32_local(function);
        let right_offset = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let read_idx = schema.reserve_i32_local(function);
        let left_unit = schema.reserve_i32_local(function);
        let right_unit = schema.reserve_i32_local(function);
        let left_hash = schema.reserve_i64_local(function);
        let right_hash = schema.reserve_i64_local(function);

        let emit_ascii_fold_unit = |unit: I32Local, function: &mut Function| {
            unit.load(function);
            function.instruction(&Instruction::I32Const(i32::from(b'A')));
            function.instruction(&Instruction::I32Sub);
            function.instruction(&Instruction::I32Const(25));
            function.instruction(&Instruction::I32LeU);
            function.instruction(&Instruction::If(BlockType::Empty));
            unit.load(function);
            function.instruction(&Instruction::I32Const(i32::from(b'a' - b'A')));
            function.instruction(&Instruction::I32Add);
            unit.store(function);
            function.instruction(&Instruction::End);
        };

        function.instruction(&Instruction::I32Const(1));
        result.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        let done = function.label_depth();

        // Identical String references always have identical contents.
        let _ = left.load(schema, function);
        let _ = right.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.branch_if_to_label(done);

        function.instruction(&Instruction::I32Const(0));
        result.store(function);
        self.emit_string_length_i32(left, function);
        left_length.store(function);
        self.emit_string_length_i32(right, function);
        right_length.store(function);
        left_length.load(function);
        right_length.load(function);
        function.instruction(&Instruction::I32Ne);
        function.branch_if_to_label(done);

        left_length.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I32Const(1));
        result.store(function);
        function.branch_to_label(done);
        function.instruction(&Instruction::End);

        // Prepared raw key hashes are a pure function of the code units, so
        // two different prepared hashes prove different exact contents.
        schema
            .field(StringValueSchema::RAW_KEY_HASH)
            .read(left, schema, function)
            .store_i64(left_hash, function);
        schema
            .field(StringValueSchema::RAW_KEY_HASH)
            .read(right, schema, function)
            .store_i64(right_hash, function);
        ascii_case_folding.load(function);
        function.instruction(&Instruction::I32Eqz);
        left_hash.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        right_hash.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        left_hash.load(function);
        right_hash.load(function);
        function.instruction(&Instruction::I64Ne);
        function.instruction(&Instruction::I32And);
        function.branch_if_to_label(done);

        let emit_scalar_eq_loop =
            |emit_read_pair: &dyn Fn(I32Local, I32Local, I32Local, &mut Function),
             function: &mut Function| {
                function.instruction(&Instruction::I32Const(1));
                result.store(function);
                function.instruction(&Instruction::I32Const(0));
                index.store(function);
                ascii_case_folding.load(function);
                function.instruction(&Instruction::If(BlockType::Empty));
                function.instruction(&Instruction::Loop(BlockType::Empty));
                let loop_label = function.label_depth();
                index.load(function);
                left_length.load(function);
                function.instruction(&Instruction::I32GeU);
                function.branch_if_to_label(done);
                emit_read_pair(index, left_unit, right_unit, function);
                emit_ascii_fold_unit(left_unit, function);
                emit_ascii_fold_unit(right_unit, function);
                left_unit.load(function);
                right_unit.load(function);
                function.instruction(&Instruction::I32Ne);
                function.instruction(&Instruction::If(BlockType::Empty));
                function.instruction(&Instruction::I32Const(0));
                result.store(function);
                function.branch_to_label(done);
                function.instruction(&Instruction::End);
                index.load(function);
                function.instruction(&Instruction::I32Const(1));
                function.instruction(&Instruction::I32Add);
                index.store(function);
                function.branch_to_label(loop_label);
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::Else);
                function.instruction(&Instruction::Loop(BlockType::Empty));
                let loop_label = function.label_depth();
                index.load(function);
                left_length.load(function);
                function.instruction(&Instruction::I32GeU);
                function.branch_if_to_label(done);
                emit_read_pair(index, left_unit, right_unit, function);
                left_unit.load(function);
                right_unit.load(function);
                function.instruction(&Instruction::I32Ne);
                function.instruction(&Instruction::If(BlockType::Empty));
                function.instruction(&Instruction::I32Const(0));
                result.store(function);
                function.branch_to_label(done);
                function.instruction(&Instruction::End);
                index.load(function);
                function.instruction(&Instruction::I32Const(1));
                function.instruction(&Instruction::I32Add);
                index.store(function);
                function.branch_to_label(loop_label);
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::End);
            };

        let helper_base = self.runtime_helper_base;
        left.if_subtype_else::<Latin1String, _>(
            schema,
            &mut (),
            function,
            |l_l1_ref, _, function| {
                // === left is Latin1String ===
                let l_l1 = schema
                    .reserve_gc_local(function)
                    .initialize(l_l1_ref, function);
                let l_bytes = schema.reserve_gc_local(function).initialize(
                    schema
                        .field(Latin1StringSchema::BYTES)
                        .read(&l_l1, schema, function)
                        .reference(),
                    function,
                );
                schema
                    .field(Latin1StringSchema::OFFSET)
                    .read(&l_l1, schema, function)
                    .store(left_offset, function);
                l_l1.clear(function);

                right.if_subtype_else::<Latin1String, _>(
                    schema,
                    &mut (),
                    function,
                    |r_l1_ref, _, function| {
                        // --- (Latin1String, Latin1String) hot path ---
                        let r_l1 = schema
                            .reserve_gc_local(function)
                            .initialize(r_l1_ref, function);
                        let r_bytes = schema.reserve_gc_local(function).initialize(
                            schema
                                .field(Latin1StringSchema::BYTES)
                                .read(&r_l1, schema, function)
                                .reference(),
                            function,
                        );
                        schema
                            .field(Latin1StringSchema::OFFSET)
                            .read(&r_l1, schema, function)
                            .store(right_offset, function);
                        r_l1.clear(function);

                        let _ = l_bytes.load(schema, function);
                        let _ = r_bytes.load(schema, function);
                        function.instruction(&Instruction::RefEq);
                        left_offset.load(function);
                        right_offset.load(function);
                        function.instruction(&Instruction::I32Eq);
                        function.instruction(&Instruction::I32And);
                        function.instruction(&Instruction::If(BlockType::Empty));
                        function.instruction(&Instruction::I32Const(1));
                        result.store(function);
                        function.branch_to_label(done);
                        function.instruction(&Instruction::End);

                        if let Some(base) = helper_base {
                            ascii_case_folding.load(function);
                            function.instruction(&Instruction::I32Eqz);
                            left_length.load(function);
                            function.instruction(&Instruction::I32Const(16));
                            function.instruction(&Instruction::I32GeU);
                            function.instruction(&Instruction::I32And);
                            function.instruction(&Instruction::If(BlockType::Empty));
                            schema
                                .call_helper(
                                    crate::runtime_helpers::Latin1EqualArguments::new(
                                        &l_bytes,
                                        left_offset,
                                        &r_bytes,
                                        right_offset,
                                        left_length,
                                    ),
                                    base,
                                    function,
                                )
                                .store(result, function);
                            function.branch_to_label(done);
                            function.instruction(&Instruction::End);
                        }
                        emit_scalar_eq_loop(
                            &|idx, lu, ru, f| {
                                left_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                byte_array.read(&l_bytes, read_idx, schema, f).store(lu, f);
                                right_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                byte_array.read(&r_bytes, read_idx, schema, f).store(ru, f);
                            },
                            function,
                        );
                        r_bytes.clear(function);
                    },
                    |_, function| {
                        // --- (Latin1String, Utf16String) ---
                        let r_u16 = schema.reserve_gc_local(function).initialize(
                            right
                                .load(schema, function)
                                .cast_subtype::<Utf16String>(schema, function),
                            function,
                        );
                        let r_units = schema.reserve_gc_local(function).initialize(
                            schema
                                .field(Utf16StringSchema::UNITS)
                                .read(&r_u16, schema, function)
                                .reference(),
                            function,
                        );
                        schema
                            .field(Utf16StringSchema::OFFSET)
                            .read(&r_u16, schema, function)
                            .store(right_offset, function);
                        r_u16.clear(function);
                        emit_scalar_eq_loop(
                            &|idx, lu, ru, f| {
                                left_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                byte_array.read(&l_bytes, read_idx, schema, f).store(lu, f);
                                right_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                unit_array.read(&r_units, read_idx, schema, f).store(ru, f);
                            },
                            function,
                        );
                        r_units.clear(function);
                    },
                );
                l_bytes.clear(function);
            },
            |_, function| {
                // === left is Utf16String ===
                let l_u16 = schema.reserve_gc_local(function).initialize(
                    left.load(schema, function)
                        .cast_subtype::<Utf16String>(schema, function),
                    function,
                );
                let l_units = schema.reserve_gc_local(function).initialize(
                    schema
                        .field(Utf16StringSchema::UNITS)
                        .read(&l_u16, schema, function)
                        .reference(),
                    function,
                );
                schema
                    .field(Utf16StringSchema::OFFSET)
                    .read(&l_u16, schema, function)
                    .store(left_offset, function);
                l_u16.clear(function);

                right.if_subtype_else::<Latin1String, _>(
                    schema,
                    &mut (),
                    function,
                    |r_l1_ref, _, function| {
                        // --- (Utf16String, Latin1String) ---
                        let r_l1 = schema
                            .reserve_gc_local(function)
                            .initialize(r_l1_ref, function);
                        let r_bytes = schema.reserve_gc_local(function).initialize(
                            schema
                                .field(Latin1StringSchema::BYTES)
                                .read(&r_l1, schema, function)
                                .reference(),
                            function,
                        );
                        schema
                            .field(Latin1StringSchema::OFFSET)
                            .read(&r_l1, schema, function)
                            .store(right_offset, function);
                        r_l1.clear(function);
                        emit_scalar_eq_loop(
                            &|idx, lu, ru, f| {
                                left_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                unit_array.read(&l_units, read_idx, schema, f).store(lu, f);
                                right_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                byte_array.read(&r_bytes, read_idx, schema, f).store(ru, f);
                            },
                            function,
                        );
                        r_bytes.clear(function);
                    },
                    |_, function| {
                        // --- (Utf16String, Utf16String) ---
                        let r_u16 = schema.reserve_gc_local(function).initialize(
                            right
                                .load(schema, function)
                                .cast_subtype::<Utf16String>(schema, function),
                            function,
                        );
                        let r_units = schema.reserve_gc_local(function).initialize(
                            schema
                                .field(Utf16StringSchema::UNITS)
                                .read(&r_u16, schema, function)
                                .reference(),
                            function,
                        );
                        schema
                            .field(Utf16StringSchema::OFFSET)
                            .read(&r_u16, schema, function)
                            .store(right_offset, function);
                        r_u16.clear(function);

                        let _ = l_units.load(schema, function);
                        let _ = r_units.load(schema, function);
                        function.instruction(&Instruction::RefEq);
                        left_offset.load(function);
                        right_offset.load(function);
                        function.instruction(&Instruction::I32Eq);
                        function.instruction(&Instruction::I32And);
                        function.instruction(&Instruction::If(BlockType::Empty));
                        function.instruction(&Instruction::I32Const(1));
                        result.store(function);
                        function.branch_to_label(done);
                        function.instruction(&Instruction::End);

                        if let Some(base) = helper_base {
                            ascii_case_folding.load(function);
                            function.instruction(&Instruction::I32Eqz);
                            left_length.load(function);
                            function.instruction(&Instruction::I32Const(8));
                            function.instruction(&Instruction::I32GeU);
                            function.instruction(&Instruction::I32And);
                            function.instruction(&Instruction::If(BlockType::Empty));
                            schema
                                .call_helper(
                                    crate::runtime_helpers::CodeUnitEqualArguments::new(
                                        &l_units,
                                        left_offset,
                                        &r_units,
                                        right_offset,
                                        left_length,
                                    ),
                                    base,
                                    function,
                                )
                                .store(result, function);
                            function.branch_to_label(done);
                            function.instruction(&Instruction::End);
                        }
                        emit_scalar_eq_loop(
                            &|idx, lu, ru, f| {
                                left_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                unit_array.read(&l_units, read_idx, schema, f).store(lu, f);
                                right_offset.load(f);
                                idx.load(f);
                                f.instruction(&Instruction::I32Add);
                                read_idx.store(f);
                                unit_array.read(&r_units, read_idx, schema, f).store(ru, f);
                            },
                            function,
                        );
                        r_units.clear(function);
                    },
                );
                l_units.clear(function);
            },
        );
        function.instruction(&Instruction::End);

        schema.release_i64_local(right_hash, function);
        schema.release_i64_local(left_hash, function);
        schema.release_i32_local(right_unit, function);
        schema.release_i32_local(left_unit, function);
        schema.release_i32_local(read_idx, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(right_offset, function);
        schema.release_i32_local(left_offset, function);
        schema.release_i32_local(right_length, function);
        schema.release_i32_local(left_length, function);
    }

    fn try_compile_string_literal_equality_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let (text, operand) = match (&left.expr, &right.expr) {
            (ExprIr::String(text), _) => (text, right),
            (_, ExprIr::String(text)) => (text, left),
            _ => return Ok(false),
        };
        // A literal has no observable evaluation. GetValue of the other
        // operand still runs, including its abrupt route, before comparison.
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        self.compile_expr_to_value(operand, &value, function)?;
        self.emit_value_tag_is_i32(&value, WasmRuntimeValueTag::String, function);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        let string = schema.reserve_gc_local(function).initialize(
            value.cast_reference::<StringValue>(schema, function),
            function,
        );
        if let Some(base) = self.runtime_helper_base.filter(|_| {
            self.uses_heap
                && self.outline_string_equality
                && self.is_source_body
                && !self.compact_source_operations()
        }) {
            self.emit_literal_extent_equality_i32(&string, text, base, function)?;
        } else {
            let literal = schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(text, function)?,
                function,
            );
            self.emit_string_payload_equality_i32(&string, &literal, function);
            literal.clear(function);
        }
        string.clear(function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        value.clear(function);
        Ok(true)
    }

    /// A mismatch needs neither a literal root nor an equality call. A
    /// matching empty or one-unit literal can be compared completely here.
    fn emit_literal_extent_equality_i32(
        &self,
        string: &GcLocal<StringValue>,
        text: &str,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let expected = scriptw_ir::decode_js_string_utf16(text);
        self.emit_string_length_i32(string, function);
        function.instruction(&Instruction::I32Const(expected.len() as i32));
        function.instruction(&Instruction::I32Eq);
        if !expected.is_empty() {
            function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
            if let [unit] = expected.as_slice() {
                self.emit_string_code_unit_at_i32(
                    string,
                    crate::gc_types::GcIndex::Constant(0),
                    function,
                );
                function.instruction(&Instruction::I32Const(i32::from(*unit)));
                function.instruction(&Instruction::I32Eq);
            } else {
                self.emit_equal_length_pooled_string_equality_i32(string, text, base, function)?;
            }
            function.instruction(&Instruction::Else);
            function.instruction(&Instruction::I32Const(0));
            function.instruction(&Instruction::End);
        }
        Ok(())
    }

    fn emit_equal_length_pooled_string_equality_i32(
        &self,
        string: &GcLocal<StringValue>,
        text: &str,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let literal = schema.reserve_non_null_gc_local(function).initialize(
            self.emit_interned_string_reference(text, function)?,
            function,
        );
        let _ = string.load(schema, function);
        let _ = literal.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        let fold = schema.reserve_i32_local(function);
        fold.set_constant(0, function);
        let result = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::StringEqualityArguments::new(string, &literal, fold),
                base,
                function,
            )
            .store(result, function);
        result.load(function);
        schema.release_i32_local(result, function);
        schema.release_i32_local(fold, function);
        function.instruction(&Instruction::End);
        literal.clear(function);
        Ok(())
    }

    pub(crate) fn compile_strict_equality_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.try_compile_int32_equality_i32(left, right, function)?
            || self.try_compile_typeof_comparison_i32(left, right, function)?
            || self.try_compile_strict_singleton_comparison_i32(left, right, function)?
            || self.try_compile_string_unit_comparison_i32(left, right, function)?
            || self.try_compile_string_literal_equality_i32(left, right, function)?
        {
            return Ok(());
        }
        let left_value = self.runtime_schema().reserve_value_local(function);
        let right_value = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(left, &left_value, function)?;
        self.compile_expr_to_value(right, &right_value, function)?;
        self.emit_tagged_payload_equality_i32(&left_value, &right_value, function)?;
        right_value.clear(function);
        left_value.clear(function);
        Ok(())
    }

    pub(crate) fn emit_assert_same_value(
        &mut self,
        actual: &TypedExpr,
        expected: &TypedExpr,
        message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.compile_same_value_i32(actual, expected, function)?;
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let error = self.runtime_schema().reserve_completion(function);
        self.emit_throw_runtime_error(NativeErrorKind::Error, message, &error, function)?;
        self.completion().copy_from(&error, function);
        error.clear(function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_same_value_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let left_value = self.runtime_schema().reserve_value_local(function);
        let right_value = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(left, &left_value, function)?;
        self.compile_expr_to_value(right, &right_value, function)?;
        self.emit_tagged_payload_same_value_i32(&left_value, &right_value, function)?;
        right_value.clear(function);
        left_value.clear(function);
        Ok(())
    }

    pub(crate) fn emit_tagged_payload_same_value_i32(
        &self,
        left: &ValueLocals,
        right: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_equality_i32(left, right, NumberEquality::SameValue, function)
    }

    pub(crate) fn emit_tagged_payload_same_value_zero_i32(
        &self,
        left: &ValueLocals,
        right: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_equality_i32(left, right, NumberEquality::SameValueZero, function)
    }

    pub(crate) fn emit_tagged_payload_equality_i32(
        &self,
        left: &ValueLocals,
        right: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_value_equality_i32(left, right, NumberEquality::Strict, function)
    }

    fn emit_value_equality_i32(
        &self,
        left: &ValueLocals,
        right: &ValueLocals,
        numbers: NumberEquality,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        left.tag().load(function);
        right.tag().load(function);
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        match numbers {
            NumberEquality::SameValue => {
                left.scalar().load(function);
                right.scalar().load(function);
                function.instruction(&Instruction::I64Eq);
            }
            NumberEquality::Strict | NumberEquality::SameValueZero => {
                left.scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                right.scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                function.instruction(&Instruction::F64Eq);
            }
        }
        match numbers {
            NumberEquality::Strict => {}
            NumberEquality::SameValue | NumberEquality::SameValueZero => {
                for value in [left, right] {
                    value.scalar().load(function);
                    function.instruction(&Instruction::F64ReinterpretI64);
                    value.scalar().load(function);
                    function.instruction(&Instruction::F64ReinterpretI64);
                    function.instruction(&Instruction::F64Ne);
                }
                function.instruction(&Instruction::I32And);
                function.instruction(&Instruction::I32Or);
            }
        }
        function.instruction(&Instruction::Else);
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        // Pooled/interned strings are usually the same reference.
        left.reference().load(function);
        right.reference().load(function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        let left_string_slot = schema.reserve_gc_local(function);
        let left_string = left_string_slot.initialize(
            left.cast_reference::<StringValue>(schema, function),
            function,
        );
        let right_string_slot = schema.reserve_gc_local(function);
        let right_string = right_string_slot.initialize(
            right.cast_reference::<StringValue>(schema, function),
            function,
        );
        self.emit_string_payload_equality_i32(&left_string, &right_string, function);
        right_string.clear(function);
        left_string.clear(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        if self.has_bigint() {
            left.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
            function.instruction(&Instruction::I32Eq);
            // Of an operator's operand types, BigInt is the unusual one.
            function.unlikely(&Instruction::If(BlockType::Result(ValType::I32)));
            let left_bigint_slot = schema.reserve_gc_local(function);
            let left_bigint = left_bigint_slot.initialize(
                left.cast_reference::<BigIntValue>(schema, function),
                function,
            );
            let right_bigint_slot = schema.reserve_gc_local(function);
            let right_bigint = right_bigint_slot.initialize(
                right.cast_reference::<BigIntValue>(schema, function),
                function,
            );
            self.emit_bigint_equality_i32(&left_bigint, &right_bigint, function)?;
            right_bigint.clear(function);
            left_bigint.clear(function);
            function.instruction(&Instruction::Else);
        }
        self.compile_nullish_tagged_i32(left.tag(), function)?;
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        left.scalar().load(function);
        right.scalar().load(function);
        function.instruction(&Instruction::I64Eq);
        function.instruction(&Instruction::Else);
        left.reference().load(function);
        right.reference().load(function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        if self.has_bigint() {
            function.instruction(&Instruction::End);
        }
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_bigint_equality_i32(
        &self,
        left: &GcLocal<BigIntValue>,
        right: &GcLocal<BigIntValue>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_bigint() {
            function.instruction(&Instruction::Unreachable);
            return Ok(());
        }
        let schema = self.runtime_schema();
        let result = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::BigIntEqualityArguments::new(left, right),
                self.runtime_helper_base()?,
                function,
            )
            .store(result, function);
        result.load(function);
        schema.release_i32_local(result, function);
        Ok(())
    }
}

/// The same exact binary64 ToUint32 kernel serves tagged operations and proved
/// Number bodies; the latter do not need a temporary tagged Value.
pub(crate) fn emit_number_to_uint32_payload(
    number_payload_local: crate::gc_types::I64Local,
    out_local: crate::gc_types::I64Local,
    function: &mut Function,
) {
    // Below 2^63 in magnitude the saturating i64 truncation is trunc(x)
    // exactly, and ToUint32 is its low 32 bits. NaN, larger magnitudes and
    // the infinities take the modular kernel, whose rounding operators call
    // the host on the baseline x86-64 target.
    number_payload_local.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    function.instruction(&Instruction::F64Abs);
    function.instruction(&Instruction::F64Const(Ieee64::from(
        9_223_372_036_854_775_808.0,
    )));
    function.instruction(&Instruction::F64Lt);
    function.instruction(&Instruction::If(BlockType::Empty));
    number_payload_local.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    function.instruction(&Instruction::I64TruncSatF64S);
    function.instruction(&Instruction::I64Const(0xFFFF_FFFF));
    function.instruction(&Instruction::I64And);
    out_local.store(function);
    function.instruction(&Instruction::Else);
    number_payload_local.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    function.instruction(&Instruction::F64Trunc);
    function.instruction(&Instruction::I64ReinterpretF64);
    out_local.store(function);

    out_local.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    out_local.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    function.instruction(&Instruction::F64Const(Ieee64::from(4_294_967_296.0)));
    function.instruction(&Instruction::F64Div);
    function.instruction(&Instruction::F64Floor);
    function.instruction(&Instruction::F64Const(Ieee64::from(4_294_967_296.0)));
    function.instruction(&Instruction::F64Mul);
    function.instruction(&Instruction::F64Sub);
    function.instruction(&Instruction::I64TruncSatF64U);
    out_local.store(function);
    function.instruction(&Instruction::End);
}

/// One Number operand of a binary bitwise operator: a runtime payload, or
/// a literal whose ToUint32 the compiler applied. ToInt32 and ToUint32 have
/// the same low 32 bits, which is all the 32-bit operators read.
#[derive(Clone, Copy)]
pub(crate) enum BitwiseOperand {
    Payload(I64Local),
    Uint32(u32),
}

impl BitwiseOperand {
    /// The literal operand of a Number expression, if it is one.
    pub(crate) fn literal(value: &TypedExpr) -> Option<u32> {
        match value.expr {
            ExprIr::Number(bits) => Some(number_to_uint32(f64::from_bits(bits))),
            _ => None,
        }
    }

    fn emit_uint32(self, schema: &crate::gc_types::RuntimeSchema, function: &mut Function) {
        match self {
            Self::Payload(payload) => {
                let bits = schema.reserve_i64_local(function);
                emit_number_to_uint32_payload(payload, bits, function);
                bits.load(function);
                function.instruction(&Instruction::I32WrapI64);
                schema.release_i64_local(bits, function);
            }
            Self::Uint32(value) => {
                function.instruction(&Instruction::I32Const(value as i32));
            }
        }
    }
}

/// ToUint32 (ECMA-262 7.1.7) of a Number: NaN and the infinities are +0,
/// otherwise the truncated integer modulo 2^32. f64 `%` is exact, and both
/// operands of the correction are integers below 2^53.
pub(crate) fn number_to_uint32(value: f64) -> u32 {
    if !value.is_finite() {
        return 0;
    }
    let modulus = 4_294_967_296.0;
    let remainder = value.trunc() % modulus;
    let remainder = if remainder < 0.0 {
        remainder + modulus
    } else {
        remainder
    };
    remainder as u32
}

pub(crate) fn emit_number_bitwise_payload(
    schema: &crate::gc_types::RuntimeSchema,
    op: BitwiseBinaryOp,
    left: I64Local,
    right: I64Local,
    output: I64Local,
    function: &mut Function,
) {
    emit_number_bitwise_operands(
        schema,
        op,
        BitwiseOperand::Payload(left),
        BitwiseOperand::Payload(right),
        output,
        function,
    );
}

pub(crate) fn emit_number_bitwise_operands(
    schema: &crate::gc_types::RuntimeSchema,
    op: BitwiseBinaryOp,
    left: BitwiseOperand,
    right: BitwiseOperand,
    output: I64Local,
    function: &mut Function,
) {
    left.emit_uint32(schema, function);
    right.emit_uint32(schema, function);
    match op {
        BitwiseBinaryOp::And => function.instruction(&Instruction::I32And),
        BitwiseBinaryOp::Or => function.instruction(&Instruction::I32Or),
        BitwiseBinaryOp::Xor => function.instruction(&Instruction::I32Xor),
        BitwiseBinaryOp::Shl => function.instruction(&Instruction::I32Shl),
        BitwiseBinaryOp::Shr => function.instruction(&Instruction::I32ShrS),
        BitwiseBinaryOp::UShr => function.instruction(&Instruction::I32ShrU),
    };
    function.instruction(&if matches!(op, BitwiseBinaryOp::UShr) {
        Instruction::F64ConvertI32U
    } else {
        Instruction::F64ConvertI32S
    });
    function.instruction(&Instruction::I64ReinterpretF64);
    output.store(function);
}

#[cfg(test)]
mod bitwise_literal_tests {
    use super::number_to_uint32;

    #[test]
    fn literal_operands_fold_to_the_exact_to_uint32() {
        for (value, expected) in [
            (7.0, 7),
            (-1.0, u32::MAX),
            (4_294_967_296.0, 0),
            (4_294_967_297.5, 1),
            (-0.0, 0),
            (0.9, 0),
            (-0.9, 0),
            (-4_294_967_297.0, u32::MAX),
            (2_147_483_648.0, 2_147_483_648),
            (-2_147_483_649.0, 2_147_483_647),
            (9_007_199_254_740_992.0, 0),
            (1e20, 1_661_992_960),
            (-1e20, 2_632_974_336),
            (f64::NAN, 0),
            (f64::INFINITY, 0),
            (f64::NEG_INFINITY, 0),
        ] {
            assert_eq!(number_to_uint32(value), expected, "{value}");
        }
    }
}
