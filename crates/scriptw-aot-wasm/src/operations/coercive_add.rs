use super::*;
use crate::runtime_helpers::{CoerciveAddArguments, CoerciveAddParameters, HelperParameters};

#[derive(Clone, Copy)]
enum StringAddSide {
    Left,
    Right,
}

/// An addition whose syntax expects a String operand. The expectation
/// selects the emitted test and nothing else: the test itself reads the live
/// tags, so a wrong expectation only reaches the general kernel.
enum StringAddSite<'a> {
    /// One operand is the empty String literal, which contributes no code
    /// units: the other operand's String is the whole result.
    Empty { literal: StringAddSide },
    /// One operand is expected to be a String.
    Expected { side: StringAddSide },
    /// `(a + b) + c` whose inner addition is an `Expected` site: three
    /// Strings, or two Strings followed by a Number, concatenate into one
    /// result without the intermediate one.
    Chain {
        inner_lhs: &'a TypedExpr,
        inner_rhs: &'a TypedExpr,
        inner_side: StringAddSide,
    },
}

impl<'a> StringAddSite<'a> {
    fn for_operands(lhs: &'a TypedExpr, rhs: &'a TypedExpr) -> Option<Self> {
        let string = |operand: &TypedExpr| operand.kind == ValueKind::String;
        let empty =
            |operand: &TypedExpr| matches!(&operand.expr, ExprIr::String(text) if text.is_empty());
        if empty(lhs) {
            return Some(Self::Empty {
                literal: StringAddSide::Left,
            });
        }
        if empty(rhs) {
            return Some(Self::Empty {
                literal: StringAddSide::Right,
            });
        }
        if string(lhs) {
            if let ExprIr::StringConcat {
                lhs: inner_lhs,
                rhs: inner_rhs,
            }
            | ExprIr::CoerciveAdd {
                lhs: inner_lhs,
                rhs: inner_rhs,
            } = &lhs.expr
            {
                if let Some(StringAddSite::Expected { side }) =
                    StringAddSite::for_operands(inner_lhs, inner_rhs)
                {
                    return Some(Self::Chain {
                        inner_lhs,
                        inner_rhs,
                        inner_side: side,
                    });
                }
            }
            return Some(Self::Expected {
                side: StringAddSide::Left,
            });
        }
        string(rhs).then_some(Self::Expected {
            side: StringAddSide::Right,
        })
    }
}

impl FunctionBuilder<'_> {
    /// Evaluation stays in P; non-Number pairs retain R's complete coercion owner.
    pub(crate) fn compile_coercive_add_to_locals(
        &mut self,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if lhs.kind == ValueKind::Number && rhs.kind == ValueKind::Number {
            return self.compile_binary_number_to_value(
                ArithmeticBinaryOp::Add,
                lhs,
                rhs,
                output,
                function,
            );
        }
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        match (!self.compact_source_operations())
            .then(|| StringAddSite::for_operands(lhs, rhs))
            .flatten()
        {
            Some(site) => {
                let result = schema.reserve_completion(function);
                self.compile_string_add_site(site, lhs, rhs, &left, &right, &result, function)?;
                right.clear(function);
                left.clear(function);
                self.finish_coercive_add_completion(&result, function)?;
                output.copy_from(result.value(), function);
                result.clear(function);
            }
            None => {
                // Both GetValue operations complete before the first
                // ToPrimitive call.
                self.compile_expr_to_value(lhs, &left, function)?;
                self.compile_expr_to_value(rhs, &right, function)?;
                self.emit_coercive_add_to_value(&left, &right, output, function)?;
                right.clear(function);
                left.clear(function);
            }
        }
        Ok(())
    }

    fn emit_coercive_add_to_value(
        &mut self,
        left: &ValueLocals,
        right: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.functions.property_access.shares_loops() {
            let realm = self.emit_execution_realm(function);
            self.emit_call_value_helper_or_propagate(
                CoerciveAddArguments::new(
                    left,
                    right,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                output,
                function,
            )?;
            realm.clear(function);
            return Ok(());
        }
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        right.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        left.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        right.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Add);
        function.instruction(&Instruction::I64ReinterpretF64);
        output.scalar().store(function);
        output.set_number(output.scalar(), function);
        function.instruction(&Instruction::Else);
        // Operands that are not both Numbers go to R's complete addition.
        function.rarely_reached();
        let realm = self.emit_execution_realm(function);
        self.emit_call_value_helper_or_propagate(
            CoerciveAddArguments::new(
                left,
                right,
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            output,
            function,
        )?;
        realm.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Borrow once-evaluated rooted operands. The caller releases its roots
    /// before routing abrupt completion. Actual Number pairs need no coercion;
    /// all other pairs retain R's existing observable addition owner.
    pub(crate) fn emit_coercive_add_completion_from_values(
        &mut self,
        left: &ValueLocals,
        right: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.functions.property_access.shares_loops() {
            return self.emit_coercive_add_kernel_call(left, right, result, function);
        }
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        right.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        left.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        right.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Add);
        function.instruction(&Instruction::I64ReinterpretF64);
        result.value().scalar().store(function);
        result.value().set_number(result.value().scalar(), function);
        result.set_normal(result.value(), function);
        function.instruction(&Instruction::Else);
        // Operands that are not both Numbers go to R's complete addition.
        function.rarely_reached();
        let realm = self.emit_execution_realm(function);
        self.emit_call_value_helper_or_propagate(
            CoerciveAddArguments::new(
                left,
                right,
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            result.value(),
            function,
        )?;
        realm.clear(function);
        result.set_kind(CompletionKind::Normal, function);
        result.target().set_constant(0, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// A site whose syntax expects a String operand. The emitted test reads
    /// the live tags: with a String on the expected side and a String or a
    /// Number on the other, ToPrimitive returns both operands unchanged and
    /// calls nothing, ToString of the Number is Number::toString, and the
    /// result is the concatenation. Every other pair of tags, the Number
    /// pair included, enters the general kernel with the operands as they
    /// were evaluated.
    #[allow(clippy::too_many_arguments)]
    fn compile_string_add_site(
        &mut self,
        site: StringAddSite<'_>,
        lhs: &TypedExpr,
        rhs: &TypedExpr,
        left: &ValueLocals,
        right: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        match site {
            StringAddSite::Empty { literal } => {
                // The literal has no evaluation to order against the other
                // operand; only the general kernel needs its value.
                let (literal_operand, literal_value, other_operand, other_value) = match literal {
                    StringAddSide::Left => (lhs, left, rhs, right),
                    StringAddSide::Right => (rhs, right, lhs, left),
                };
                self.compile_expr_to_value(other_operand, other_value, function)?;
                let done = self.open_frame(ControlFrameKind::Block, function);
                let general = self.open_frame(ControlFrameKind::Block, function);
                let text = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                self.emit_string_add_operand_or_branch(other_value, &text, general, function)?;
                self.emit_string_add_result(&text, result, function);
                text.clear(function);
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                self.compile_expr_to_value(literal_operand, literal_value, function)?;
                self.emit_coercive_add_kernel_call(left, right, result, function)?;
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
            }
            StringAddSite::Expected { side } => {
                // Both GetValue operations complete before either conversion.
                self.compile_expr_to_value(lhs, left, function)?;
                self.compile_expr_to_value(rhs, right, function)?;
                let done = self.open_frame(ControlFrameKind::Block, function);
                let general = self.open_frame(ControlFrameKind::Block, function);
                if matches!(side, StringAddSide::Left) {
                    // Direct fused String + Number helper avoids allocating an
                    // intermediate decimal StringValue and checking bounds twice.
                    left.tag().load(function);
                    function
                        .instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
                    function.instruction(&Instruction::I32Eq);
                    right.tag().load(function);
                    function
                        .instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
                    function.instruction(&Instruction::I32Eq);
                    function.instruction(&Instruction::I32And);
                    self.open_frame(ControlFrameKind::If, function);
                    let prefix = schema.reserve_gc_local(function).initialize(
                        left.cast_reference::<StringValue>(schema, function),
                        function,
                    );
                    let fused = schema
                        .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                        .initialize(
                            schema.helper_reference_on_stack(schema.call_helper(
                                crate::runtime_helpers::StringConcatStringNumberArguments::new(
                                    &prefix,
                                    right.scalar(),
                                ),
                                self.runtime_helper_base()?,
                                function,
                            )),
                            function,
                        );
                    prefix.clear(function);
                    fused.load(schema, function).is_null(function);
                    self.emit_branch_if_to_target(general, function);
                    self.emit_string_add_result(&fused, result, function);
                    fused.clear(function);
                    self.emit_branch_to_target(done, function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                }
                let first = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                let second = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                self.emit_string_add_pair_or_branch(
                    side, left, right, &first, &second, general, function,
                )?;
                // An over-long result is the general kernel's RangeError.
                self.emit_string_parts_exceed_limit_i32(&[&first, &second], function);
                self.emit_branch_if_to_target(general, function);
                let text = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize(
                        self.emit_string_concat_call(&[&first, &second], function)?
                            .nullable(),
                        function,
                    );
                self.emit_string_add_result(&text, result, function);
                text.clear(function);
                second.clear(function);
                first.clear(function);
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                self.emit_coercive_add_kernel_call(left, right, result, function)?;
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
            }
            StringAddSite::Chain {
                inner_lhs,
                inner_rhs,
                inner_side,
            } => {
                let inner_left = schema.reserve_value_local(function);
                let inner_right = schema.reserve_value_local(function);
                let first = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                let second = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                // The inner addition completes before the third operand is
                // evaluated. Its admitted conversions call nothing, so their
                // Strings wait for the third operand; otherwise its general
                // kernel leaves the inner result in `left` and both Strings
                // null.
                self.compile_expr_to_value(inner_lhs, &inner_left, function)?;
                self.compile_expr_to_value(inner_rhs, &inner_right, function)?;
                let inner_done = self.open_frame(ControlFrameKind::Block, function);
                let inner_general = self.open_frame(ControlFrameKind::Block, function);
                self.emit_string_add_pair_or_branch(
                    inner_side,
                    &inner_left,
                    &inner_right,
                    &first,
                    &second,
                    inner_general,
                    function,
                )?;
                // The inner addition throws its RangeError before the third
                // operand is evaluated: through its own general kernel.
                self.emit_string_parts_exceed_limit_i32(&[&first, &second], function);
                self.emit_branch_if_to_target(inner_general, function);
                self.emit_branch_to_target(inner_done, function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                self.emit_coercive_add_kernel_call(&inner_left, &inner_right, result, function)?;
                inner_right.reference().clear(function);
                inner_left.reference().clear(function);
                left.copy_from(result.value(), function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                inner_right.clear(function);
                inner_left.clear(function);
                self.compile_expr_to_value(rhs, right, function)?;
                let done = self.open_frame(ControlFrameKind::Block, function);
                let general = self.open_frame(ControlFrameKind::Block, function);
                first.load(schema, function).is_null(function);
                self.open_frame(ControlFrameKind::If, function);
                left.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
                function.instruction(&Instruction::I32Ne);
                self.emit_branch_if_to_target(general, function);
                first.replace(
                    left.cast_reference::<StringValue>(schema, function)
                        .nullable(),
                    function,
                );
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                let third = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                let text = schema
                    .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(function)
                    .initialize_null(schema, function);
                right.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, function);
                third.replace(
                    right
                        .cast_reference::<StringValue>(schema, function)
                        .nullable(),
                    function,
                );
                function.instruction(&Instruction::Else);
                right.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, function);
                // ToString(Number) is Number::toString, which cannot throw.
                // Fuse prefix String(s) and the Number into one helper call
                // and one allocation; null signals `MAX_STRING_LENGTH`.
                let first_string = schema.reserve_gc_local(function).initialize(
                    first.load(schema, function).require_non_null(function),
                    function,
                );
                second.load(schema, function).is_null(function);
                self.open_frame(ControlFrameKind::If, function);
                text.replace(
                    schema.helper_reference_on_stack(schema.call_helper(
                        crate::runtime_helpers::StringConcatStringNumberArguments::new(
                            &first_string,
                            right.scalar(),
                        ),
                        self.runtime_helper_base()?,
                        function,
                    )),
                    function,
                );
                function.instruction(&Instruction::Else);
                let second_string = schema.reserve_gc_local(function).initialize(
                    second.load(schema, function).require_non_null(function),
                    function,
                );
                text.replace(
                    schema.helper_reference_on_stack(schema.call_helper(
                        crate::runtime_helpers::StringConcatTwoStringsNumberArguments::new(
                            &first_string,
                            &second_string,
                            right.scalar(),
                        ),
                        self.runtime_helper_base()?,
                        function,
                    )),
                    function,
                );
                second_string.clear(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                first_string.clear(function);
                text.load(schema, function).is_null(function);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_throw_runtime_error(
                    scriptw_ir::NativeErrorKind::RangeError,
                    RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                    result,
                    function,
                )?;
                function.instruction(&Instruction::Else);
                self.emit_string_add_result(&text, result, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.emit_branch_to_target(done, function);
                function.instruction(&Instruction::Else);
                // The kernel takes the inner result as its left operand.
                second.load(schema, function).is_null(function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, function);
                text.replace(
                    self.emit_string_concat_call(&[&first, &second], function)?
                        .nullable(),
                    function,
                );
                let inner = schema.reserve_gc_local(function).initialize(
                    text.load(schema, function).require_non_null(function),
                    function,
                );
                left.set_reference(&inner, schema, function);
                inner.clear(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.emit_branch_to_target(general, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                // An over-long whole result: every conversion is complete and
                // effect-free, so throw the general kernel's RangeError here
                // rather than materialize the inner sum for it.
                self.emit_string_parts_exceed_limit_i32(&[&first, &second, &third], function);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_throw_runtime_error(
                    scriptw_ir::NativeErrorKind::RangeError,
                    RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                    result,
                    function,
                )?;
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                second.load(schema, function).is_null(function);
                self.open_frame(ControlFrameKind::If, function);
                text.replace(
                    self.emit_string_concat_call(&[&first, &third], function)?
                        .nullable(),
                    function,
                );
                function.instruction(&Instruction::Else);
                text.replace(
                    self.emit_string_concat_call(&[&first, &second, &third], function)?
                        .nullable(),
                    function,
                );
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.emit_string_add_result(&text, result, function);
                text.clear(function);
                third.clear(function);
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                self.emit_coercive_add_kernel_call(left, right, result, function)?;
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
                second.clear(function);
                first.clear(function);
            }
        }
        Ok(())
    }

    /// The Strings of an `Expected` pair in source order, or a branch to
    /// `general` before either is assigned: the expected side must be a
    /// String, the other a String or a Number.
    #[allow(clippy::too_many_arguments)]
    fn emit_string_add_pair_or_branch(
        &mut self,
        side: StringAddSide,
        left: &ValueLocals,
        right: &ValueLocals,
        first: &GcLocal<StringValue, crate::gc_types::Nullable>,
        second: &GcLocal<StringValue, crate::gc_types::Nullable>,
        general: crate::emit::ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let (expected, expected_text, other, other_text) = match side {
            StringAddSide::Left => (left, first, right, second),
            StringAddSide::Right => (right, second, left, first),
        };
        expected.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(general, function);
        self.emit_string_add_operand_or_branch(other, other_text, general, function)?;
        expected_text.replace(
            expected
                .cast_reference::<StringValue>(schema, function)
                .nullable(),
            function,
        );
        Ok(())
    }

    /// The String an operand contributes when it is a String or a Number;
    /// every other operand branches to `general` with `text` unassigned.
    fn emit_string_add_operand_or_branch(
        &mut self,
        value: &ValueLocals,
        text: &GcLocal<StringValue, crate::gc_types::Nullable>,
        general: crate::emit::ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        text.replace(
            value
                .cast_reference::<StringValue>(schema, function)
                .nullable(),
            function,
        );
        function.instruction(&Instruction::Else);
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(general, function);
        // ToString(Number) is Number::toString, which cannot throw.
        text.replace(
            self.emit_number_to_string_payload(value.scalar(), function)?
                .nullable(),
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_string_add_result(
        &mut self,
        text: &GcLocal<StringValue, crate::gc_types::Nullable>,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let string = schema.reserve_gc_local(function).initialize(
            text.load(schema, function).require_non_null(function),
            function,
        );
        result.value().set_reference(&string, schema, function);
        string.clear(function);
        result.set_normal(result.value(), function);
    }

    /// Leaves 1 when `parts` (a null part is absent) hold more than
    /// `MAX_STRING_LENGTH` code units together.
    fn emit_string_parts_exceed_limit_i32(
        &self,
        parts: &[&GcLocal<StringValue, crate::gc_types::Nullable>],
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let total = schema.reserve_i64_local(function);
        let length = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(0));
        total.store(function);
        for part in parts {
            part.load(schema, function).is_null(function);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::If(BlockType::Empty));
            let string = schema.reserve_gc_local(function).initialize(
                part.load(schema, function).require_non_null(function),
                function,
            );
            self.emit_native_gc_string_length(&string, length, function);
            string.clear(function);
            total.load(function);
            length.load(function);
            function.instruction(&Instruction::I64Add);
            total.store(function);
            function.instruction(&Instruction::End);
        }
        total.load(function);
        function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        schema.release_i64_local(length, function);
        schema.release_i64_local(total, function);
    }

    /// One String holding the code units of two or three Strings in order.
    fn emit_string_concat_call<const N: usize>(
        &mut self,
        parts: &[&GcLocal<StringValue, crate::gc_types::Nullable>; N],
        function: &mut Function,
    ) -> Result<crate::gc_types::GcStackReference<StringValue>, EmitError> {
        let schema = self.runtime_schema();
        let base = self.runtime_helper_base()?;
        let strings = parts.map(|part| {
            schema.reserve_gc_local(function).initialize(
                part.load(schema, function).require_non_null(function),
                function,
            )
        });
        let result = match &strings[..] {
            [left, right] => schema.helper_reference_on_stack(schema.call_helper(
                crate::runtime_helpers::StringConcatArguments::new(left, right),
                base,
                function,
            )),
            [first, second, third] => schema.helper_reference_on_stack(schema.call_helper(
                crate::runtime_helpers::StringConcatThreeArguments::new(first, second, third),
                base,
                function,
            )),
            _ => unreachable!("two or three Strings concatenate"),
        };
        for string in strings {
            string.clear(function);
        }
        Ok(result)
    }

    fn emit_coercive_add_kernel_call(
        &mut self,
        left: &ValueLocals,
        right: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let realm = self.emit_execution_realm(function);
        self.emit_call_value_helper_or_propagate(
            CoerciveAddArguments::new(
                left,
                right,
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            result.value(),
            function,
        )?;
        realm.clear(function);
        result.set_kind(CompletionKind::Normal, function);
        result.target().set_constant(0, function);
        Ok(())
    }

    /// Concatenation of two Strings: one allocation, no conversion.
    pub(crate) fn compile_string_concat_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringConcat);
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::StringConcatParameters>(&mut function);
        let result =
            self.emit_concat_gc_strings(&parameters.left, &parameters.right, &mut function);
        parameters.release(&mut function);
        let _result = result;
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Concatenation of three Strings: one allocation, no intermediate.
    pub(crate) fn compile_string_concat_three_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringConcatThree);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::StringConcatThreeParameters>(
                &mut function,
            );
        let result = self.emit_concat_three_gc_strings(
            [&parameters.first, &parameters.second, &parameters.third],
            &mut function,
        );
        parameters.release(&mut function);
        let _result = result;
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// An empty prefix returns the Number's String directly. A nonempty
    /// prefix and a u32 are written into one String, with null signaling
    /// that the combined length exceeds `MAX_STRING_LENGTH`.
    pub(crate) fn compile_string_concat_string_number_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::StringConcatStringNumber);
        let p = self
            .helper_parameters::<crate::runtime_helpers::StringConcatStringNumberParameters>(
                &mut f,
            );
        let result = self.emit_string_concat_prefixes_number(&[&p.left], p.right_bits, &mut f)?;
        let _result = result;
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Concatenates two Strings and a Number into one String, with null
    /// signaling that the combined length exceeds `MAX_STRING_LENGTH`.
    pub(crate) fn compile_string_concat_two_strings_number_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::StringConcatTwoStringsNumber);
        let p = self
            .helper_parameters::<crate::runtime_helpers::StringConcatTwoStringsNumberParameters>(
                &mut f,
            );
        let result =
            self.emit_string_concat_prefixes_number(&[&p.first, &p.second], p.right_bits, &mut f)?;
        let _result = result;
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Shared implementation for `StringConcatStringNumber` (one prefix) and
    /// `StringConcatTwoStringsNumber` (two prefixes): empty prefixes return
    /// `Number::toString` directly, exact `u32` Numbers format into a single
    /// `StringValue`, other Numbers fall back to `emit_number_to_string_payload`
    /// plus concatenation, and `null` signals `total > MAX_STRING_LENGTH`.
    fn emit_string_concat_prefixes_number(
        &mut self,
        prefixes: &[&GcLocal<StringValue>],
        right_bits: I64Local,
        f: &mut Function,
    ) -> Result<crate::gc_types::GcStackReference<StringValue, crate::gc_types::Nullable>, EmitError>
    {
        assert!(
            matches!(prefixes.len(), 1 | 2),
            "fused String + Number helpers take one or two prefix Strings"
        );
        let s = self.runtime_schema();
        let output = s
            .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(f)
            .initialize_null(s, f);
        let mut prefix_lengths = Vec::with_capacity(prefixes.len());
        for &prefix in prefixes {
            let len = s.reserve_i32_local(f);
            self.emit_string_length_i32(prefix, f);
            len.store(f);
            prefix_lengths.push(len);
        }

        let done = self.open_frame(ControlFrameKind::Block, f);
        match prefix_lengths.as_slice() {
            [left_len] => {
                // Keep `[LocalGet, I32Eqz, If]` exact for empty-prefix tests.
                left_len.load(f);
                f.instruction(&Instruction::I32Eqz);
            }
            [first_len, second_len] => {
                first_len.load(f);
                second_len.load(f);
                f.instruction(&Instruction::I32Or);
                f.instruction(&Instruction::I32Eqz);
            }
            _ => unreachable!("checked above"),
        }
        self.open_frame(ControlFrameKind::If, f);
        output.replace(
            self.emit_number_to_string_payload(right_bits, f)?
                .nullable(),
            f,
        );
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let emit_prefix_len64 = |f: &mut Function| match prefix_lengths.as_slice() {
            [left_len] => {
                left_len.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
            }
            [first_len, second_len] => {
                first_len.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
                second_len.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
                f.instruction(&Instruction::I64Add);
            }
            _ => unreachable!("checked above"),
        };

        let small = s.reserve_i32_local(f);
        right_bits.load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::I32TruncSatF64U);
        small.store(f);
        small.load(f);
        f.instruction(&Instruction::F64ConvertI32U);
        right_bits.load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Eq);
        self.open_frame(ControlFrameKind::If, f);
        let digits = s.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(1));
        for threshold in [
            10u32,
            100,
            1_000,
            10_000,
            100_000,
            1_000_000,
            10_000_000,
            100_000_000,
            1_000_000_000,
        ] {
            small.load(f);
            f.instruction(&Instruction::I32Const(threshold as i32));
            f.instruction(&Instruction::I32GeU);
            f.instruction(&Instruction::I32Add);
        }
        digits.store(f);
        let total64 = s.reserve_i64_local(f);
        emit_prefix_len64(f);
        digits.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Add);
        total64.store(f);
        total64.load(f);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64LeU);
        self.open_frame(ControlFrameKind::If, f);
        let total = s.reserve_i32_local(f);
        let cursor = s.reserve_i32_local(f);
        let rem = s.reserve_i32_local(f);
        let quot = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        total64.load(f);
        f.instruction(&Instruction::I32WrapI64);
        total.store(f);
        let digit_start = match prefix_lengths.as_slice() {
            [left_len] => *left_len,
            [first_len, second_len] => {
                let prefix_len = s.reserve_i32_local(f);
                // Safe in i32: total64 <= MAX_STRING_LENGTH < 2^28.
                first_len.load(f);
                second_len.load(f);
                f.instruction(&Instruction::I32Add);
                prefix_len.store(f);
                prefix_len
            }
            _ => unreachable!("checked above"),
        };
        let emit_u32_suffix =
            |f: &mut Function, write: &dyn Fn(I32Local, I32Local, &mut Function)| {
                small.load(f);
                f.instruction(&Instruction::I32Const(10));
                f.instruction(&Instruction::I32LtU);
                f.instruction(&Instruction::If(BlockType::Empty));
                small.load(f);
                f.instruction(&Instruction::I32Const(48));
                f.instruction(&Instruction::I32Add);
                unit.store(f);
                write(digit_start, unit, f);
                f.instruction(&Instruction::Else);
                total.load(f);
                cursor.store(f);
                small.load(f);
                rem.store(f);
                f.instruction(&Instruction::Loop(BlockType::Empty));
                cursor.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Sub);
                cursor.store(f);
                rem.load(f);
                f.instruction(&Instruction::I32Const(10));
                f.instruction(&Instruction::I32DivU);
                quot.store(f);
                rem.load(f);
                quot.load(f);
                f.instruction(&Instruction::I32Const(10));
                f.instruction(&Instruction::I32Mul);
                f.instruction(&Instruction::I32Sub);
                f.instruction(&Instruction::I32Const(48));
                f.instruction(&Instruction::I32Add);
                unit.store(f);
                write(cursor, unit, f);
                quot.load(f);
                rem.store(f);
                cursor.load(f);
                digit_start.load(f);
                f.instruction(&Instruction::I32Ne);
                f.instruction(&Instruction::BrIf(0));
                f.instruction(&Instruction::End);
                f.instruction(&Instruction::End);
            };
        match prefixes {
            [left] => self.emit_string_is_latin1_i32(left, f),
            [first, second] => {
                self.emit_string_is_latin1_i32(first, f);
                self.emit_string_is_latin1_i32(second, f);
                f.instruction(&Instruction::I32And);
            }
            _ => unreachable!("checked above"),
        }
        f.likely(&Instruction::If(BlockType::Empty));
        let src_offset = s.reserve_i32_local(f);
        let text =
            crate::gc_types::Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), total, f);
        for (i, &prefix) in prefixes.iter().enumerate() {
            if i == 0 {
                cursor.set_constant(0, f);
            } else {
                prefix_lengths[0].load(f);
                cursor.store(f);
            }
            let l = s.reserve_gc_local(f).initialize(
                prefix
                    .load(s, f)
                    .cast_subtype::<crate::gc_types::Latin1String>(s, f),
                f,
            );
            let bytes = s.reserve_gc_local(f).initialize(
                s.field(crate::gc_types::Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(crate::gc_types::Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(src_offset, f);
            l.clear(f);
            text.copy_concatenated_bytes_from(cursor, &bytes, src_offset, prefix_lengths[i], s, f);
            bytes.clear(f);
        }
        s.release_i32_local(src_offset, f);
        emit_u32_suffix(f, &|idx, ch, f| text.write(idx, ch, s, f));
        output.replace(text.publish(s, f).nullable(), f);
        f.instruction(&Instruction::Else);
        let text =
            crate::gc_types::StringConstruction::allocate(s, s.reserve_gc_local(f), total, f);
        for (i, &prefix) in prefixes.iter().enumerate() {
            if i == 0 {
                cursor.set_constant(0, f);
            } else {
                prefix_lengths[0].load(f);
                cursor.store(f);
            }
            text.copy_string_from(cursor, prefix, self.runtime_helper_base, s, f);
        }
        emit_u32_suffix(f, &|idx, ch, f| text.write(idx, ch, s, f));
        output.replace(text.publish(s, f).nullable(), f);
        f.instruction(&Instruction::End);
        if prefix_lengths.len() == 2 {
            s.release_i32_local(digit_start, f);
        }
        s.release_i32_local(unit, f);
        s.release_i32_local(quot, f);
        s.release_i32_local(rem, f);
        s.release_i32_local(cursor, f);
        s.release_i32_local(total, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(total64, f);
        s.release_i32_local(digits, f);
        f.instruction(&Instruction::Else);
        let right_text = s
            .reserve_gc_local(f)
            .initialize(self.emit_number_to_string_payload(right_bits, f)?, f);
        let right_len = s.reserve_i64_local(f);
        self.emit_native_gc_string_length(&right_text, right_len, f);
        emit_prefix_len64(f);
        right_len.load(f);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64LeU);
        self.open_frame(ControlFrameKind::If, f);
        let combined = match prefixes {
            [left] => self.emit_concat_gc_strings(left, &right_text, f),
            [first, second] => self.emit_concat_three_gc_strings([first, second, &right_text], f),
            _ => unreachable!("checked above"),
        };
        output.replace(combined.nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(right_len, f);
        right_text.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(small, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for len in prefix_lengths.into_iter().rev() {
            s.release_i32_local(len, f);
        }
        let value = output.load(s, f);
        output.clear(f);
        Ok(value)
    }

    /// Concatenation of two Strings with `MAX_STRING_LENGTH` check and RangeError
    /// from the caller's execution Realm.
    pub(crate) fn compile_string_concat_checked_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringConcatChecked);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::StringConcatCheckedParameters>(
                &mut function,
            );
        self.push_scope();
        self.completion().initialize(&mut function);
        let schema = self.runtime_schema();
        let left_len = schema.reserve_i64_local(&mut function);
        let right_len = schema.reserve_i64_local(&mut function);
        self.emit_native_gc_string_length(&parameters.left, left_len, &mut function);
        self.emit_native_gc_string_length(&parameters.right, right_len, &mut function);
        left_len.load(&mut function);
        right_len.load(&mut function);
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        schema.release_i64_local(right_len, &mut function);
        schema.release_i64_local(left_len, &mut function);
        self.open_frame(ControlFrameKind::If, &mut function);
        let pending = schema.reserve_completion(&mut function);
        pending.initialize(&mut function);
        self.emit_throw_runtime_error(
            scriptw_ir::NativeErrorKind::RangeError,
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            &pending,
            &mut function,
        )?;
        self.completion().copy_from(&pending, &mut function);
        pending.clear(&mut function);
        function.instruction(&Instruction::Else);
        let output = schema.reserve_value_local(&mut function);
        let combined = schema.reserve_gc_local(&mut function).initialize(
            self.emit_concat_gc_strings(&parameters.left, &parameters.right, &mut function),
            &mut function,
        );
        output.set_reference(&combined, schema, &mut function);
        self.completion().set_normal(&output, &mut function);
        combined.clear(&mut function);
        output.clear(&mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_scope();
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        self.emit_completion_return_values(self.completion(), &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Appends `ToString(right)` to a `StringValue` prefix with a fused Number
    /// fast path (`StringConcatStringNumber`) and `MAX_STRING_LENGTH` check.
    pub(crate) fn compile_string_append_value_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringAppendValue);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::StringAppendValueParameters>(
                &mut function,
            );
        self.push_scope();
        self.completion().initialize(&mut function);
        let schema = self.runtime_schema();
        let helper_base = self.runtime_helper_base()?;
        let right_string = schema
            .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(&mut function)
            .initialize_null(schema, &mut function);
        let pending = schema.reserve_completion(&mut function);
        pending.initialize(&mut function);

        let done = self.open_frame(ControlFrameKind::Block, &mut function);
        parameters.right.tag().load(&mut function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, &mut function);
        right_string.replace(
            parameters
                .right
                .cast_reference::<StringValue>(schema, &mut function)
                .nullable(),
            &mut function,
        );
        function.instruction(&Instruction::Else);
        parameters.right.tag().load(&mut function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, &mut function);
        let fused = schema
            .reserve_gc_local::<StringValue, crate::gc_types::Nullable>(&mut function)
            .initialize(
                schema.helper_reference_on_stack(schema.call_helper(
                    crate::runtime_helpers::StringConcatStringNumberArguments::new(
                        &parameters.left,
                        parameters.right.scalar(),
                    ),
                    helper_base,
                    &mut function,
                )),
                &mut function,
            );
        fused.load(schema, &mut function).is_null(&mut function);
        self.open_frame(ControlFrameKind::If, &mut function);
        self.emit_throw_runtime_error(
            scriptw_ir::NativeErrorKind::RangeError,
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            &pending,
            &mut function,
        )?;
        self.completion().copy_from(&pending, &mut function);
        function.instruction(&Instruction::Else);
        let non_null = schema.reserve_gc_local(&mut function).initialize(
            fused
                .load(schema, &mut function)
                .require_non_null(&mut function),
            &mut function,
        );
        let output = schema.reserve_value_local(&mut function);
        output.set_reference(&non_null, schema, &mut function);
        self.completion().set_normal(&output, &mut function);
        output.clear(&mut function);
        non_null.clear(&mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        fused.clear(&mut function);
        self.emit_branch_to_target(done, &mut function);
        function.instruction(&Instruction::Else);
        schema.call_value_helper_catching(
            crate::runtime_helpers::ValueToStringArguments::new(
                &parameters.right,
                self.current_environment(),
                self.current_program(),
            ),
            &pending,
            helper_base,
            &mut function,
        );
        pending.kind().load(&mut function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, &mut function);
        self.completion().copy_from(&pending, &mut function);
        self.emit_branch_to_target(done, &mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        right_string.replace(
            pending
                .value()
                .cast_reference::<StringValue>(schema, &mut function)
                .nullable(),
            &mut function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        let right_non_null = schema.reserve_gc_local(&mut function).initialize(
            right_string
                .load(schema, &mut function)
                .require_non_null(&mut function),
            &mut function,
        );
        let left_len = schema.reserve_i64_local(&mut function);
        let right_len = schema.reserve_i64_local(&mut function);
        self.emit_native_gc_string_length(&parameters.left, left_len, &mut function);
        self.emit_native_gc_string_length(&right_non_null, right_len, &mut function);
        left_len.load(&mut function);
        right_len.load(&mut function);
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        schema.release_i64_local(right_len, &mut function);
        schema.release_i64_local(left_len, &mut function);
        self.open_frame(ControlFrameKind::If, &mut function);
        self.emit_throw_runtime_error(
            scriptw_ir::NativeErrorKind::RangeError,
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            &pending,
            &mut function,
        )?;
        self.completion().copy_from(&pending, &mut function);
        function.instruction(&Instruction::Else);
        let output = schema.reserve_value_local(&mut function);
        let combined = schema.reserve_gc_local(&mut function).initialize(
            self.emit_concat_gc_strings(&parameters.left, &right_non_null, &mut function),
            &mut function,
        );
        output.set_reference(&combined, schema, &mut function);
        self.completion().set_normal(&output, &mut function);
        combined.clear(&mut function);
        output.clear(&mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        right_non_null.clear(&mut function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        pending.clear(&mut function);
        right_string.clear(&mut function);
        self.pop_scope();
        self.clear_helper_execution_realm(&mut function);
        self.clear_entry_program(&mut function);
        parameters.release(&mut function);
        self.emit_completion_return_values(self.completion(), &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn finish_coercive_add_completion(
        &mut self,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.finish_to_primitive_operation(ToPrimitiveAbruptRoute::ActiveHandler, result, function)
    }

    pub(crate) fn compile_coercive_add_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::CoerciveAdd);
        let parameters = self.helper_parameters::<CoerciveAddParameters>(&mut function);
        self.push_scope();
        self.completion().initialize(&mut function);
        let output = self.runtime_schema().reserve_value_local(&mut function);
        self.emit_coercive_add_from_values_inner(
            &parameters.left,
            &parameters.right,
            &output,
            &mut function,
        )?;
        self.completion().set_normal(&output, &mut function);
        output.clear(&mut function);
        self.pop_scope();
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        self.emit_completion_return_values(self.completion(), &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Only the registered helper compiler can emit this physical body. There
    /// is no call back to the source-expression facade or its own helper.
    /// With no helper-local handler, the existing abrupt routes return the
    /// original complete Throw; P alone selects the caller's active handler.
    fn emit_coercive_add_from_values_inner(
        &mut self,
        left_input: &ValueLocals,
        right_input: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let left = schema.reserve_value_local(function);
        let right = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        for (input, primitive) in [(left_input, &left), (right_input, &right)] {
            self.emit_tagged_to_primitive_locals(
                ToPrimitiveHint::Default,
                input,
                &pending,
                ToPrimitiveAbruptRoute::ActiveHandler,
                function,
            )?;
            primitive.copy_from(pending.value(), function);
        }
        left.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        right.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        // ToPrimitive has completed for both operands. ToString is an identity
        // only for an actual String; retain conversion and abrupt completion
        // for every other primitive, in left-to-right order. Reuse these rooted
        // values so the concatenation body and its temporary roots occur once.
        for value in [&left, &right] {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            // ToString(Number) is Number::toString, which cannot throw.
            let text = schema.reserve_gc_local(function).initialize(
                self.emit_number_to_string_payload(value.scalar(), function)?,
                function,
            );
            value.set_reference(&text, schema, function);
            text.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
            function.instruction(&Instruction::I32Ne);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_value_to_string_payload(value, &pending, function)?;
            self.finish_to_primitive_operation(
                ToPrimitiveAbruptRoute::ActiveHandler,
                &pending,
                function,
            )?;
            value.copy_from(pending.value(), function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        let left_string = schema.reserve_gc_local(function).initialize(
            left.cast_reference::<StringValue>(schema, function),
            function,
        );
        let right_string = schema.reserve_gc_local(function).initialize(
            right.cast_reference::<StringValue>(schema, function),
            function,
        );
        // Both conversions are complete; only the result's length is left.
        let lengths = schema.reserve_i64_local(function);
        let length = schema.reserve_i64_local(function);
        self.emit_native_gc_string_length(&left_string, lengths, function);
        self.emit_native_gc_string_length(&right_string, length, function);
        lengths.load(function);
        length.load(function);
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        schema.release_i64_local(length, function);
        schema.release_i64_local(lengths, function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            scriptw_ir::NativeErrorKind::RangeError,
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            &pending,
            function,
        )?;
        self.finish_to_primitive_operation(
            ToPrimitiveAbruptRoute::ActiveHandler,
            &pending,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let string = schema.reserve_gc_local(function).initialize(
            self.emit_concat_gc_strings(&left_string, &right_string, function),
            function,
        );
        output.set_reference(&string, schema, function);
        string.clear(function);
        right_string.clear(function);
        left_string.clear(function);
        function.instruction(&Instruction::Else);
        for value in [&left, &right] {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::BigInt as i32));
            function.instruction(&Instruction::I32Ne);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_value_to_number_payload(value, &pending, function)?;
            self.finish_to_primitive_operation(
                ToPrimitiveAbruptRoute::ActiveHandler,
                &pending,
                function,
            )?;
            value.copy_from(pending.value(), function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.emit_numeric_pair_agreement(&left, &right, function)?;
        self.emit_is_bigint_tag_i32(left.tag(), function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_numeric_bigint_operation(BigIntHelperOp::Add, &left, &right, output, function)?;
        function.instruction(&Instruction::Else);
        left.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        right.scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Add);
        function.instruction(&Instruction::I64ReinterpretF64);
        output.scalar().store(function);
        output.set_number(output.scalar(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        pending.clear(function);
        right.clear(function);
        left.clear(function);
        Ok(())
    }
}
