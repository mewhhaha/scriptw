//! Strict equality against a singleton or a numeric literal has one possible matching kind.
use super::*;
use crate::environments::ImmutableGlobalValue;
use crate::gc_types::{BoxedNumber, BoxedNumberSchema};
use scriptw_ir::{EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart};

enum StrictSingleton {
    Null,
    Undefined,
}

impl StrictSingleton {
    fn for_expression(expression: &TypedExpr) -> Option<Self> {
        match &expression.expr {
            ExprIr::Null => Some(Self::Null),
            ExprIr::Undefined | ExprIr::Void { .. } => Some(Self::Undefined),
            _ => None,
        }
    }

    fn tag(self) -> WasmRuntimeValueTag {
        match self {
            Self::Null => WasmRuntimeValueTag::Null,
            Self::Undefined => WasmRuntimeValueTag::Undefined,
        }
    }
}

enum StrictSingletonComparison {
    Left(StrictSingleton),
    Right(StrictSingleton),
}

impl StrictSingletonComparison {
    fn for_operands(left: &TypedExpr, right: &TypedExpr) -> Option<Self> {
        if let Some(singleton) = StrictSingleton::for_expression(left) {
            return Some(Self::Left(singleton));
        }
        StrictSingleton::for_expression(right).map(Self::Right)
    }
}

impl FunctionBuilder<'_> {
    fn is_immutable_undefined_read(&self, expression: &TypedExpr) -> bool {
        let name = match &expression.expr {
            ExprIr::GlobalPropertyRead { name } => name,
            ExprIr::EnvironmentIdentifier(read)
                if matches!(read.operation, EnvironmentIdentifierOperationIr::Read)
                    && matches!(
                        read.resolution_start(),
                        EnvironmentIdentifierResolutionStart::GlobalEnvironment
                    ) =>
            {
                &read.name
            }
            _ => return false,
        };
        matches!(
            self.immutable_global_value(name),
            Some(ImmutableGlobalValue::Undefined)
        )
    }

    pub(super) fn try_compile_strict_singleton_comparison_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let plan = match StrictSingletonComparison::for_operands(left, right) {
            Some(plan) => plan,
            None if self.is_immutable_undefined_read(left) => {
                StrictSingletonComparison::Left(StrictSingleton::Undefined)
            }
            None if self.is_immutable_undefined_read(right) => {
                StrictSingletonComparison::Right(StrictSingleton::Undefined)
            }
            None => return self.try_compile_number_literal_equality_i32(left, right, function),
        };
        let schema = self.runtime_schema();
        let (singleton, operand) = match &plan {
            StrictSingletonComparison::Left(singleton) => (singleton, right),
            StrictSingletonComparison::Right(singleton) => (singleton, left),
        };
        if self.has_packed_operand(operand) {
            let packed = schema.reserve_eqref_local(function);
            // A right-hand void may mutate the binding or run GC. Snapshot the
            // other operand in a rooted local at its original evaluation point.
            if let ExprIr::Void { expr } = &left.expr {
                let ignored = schema.reserve_value_local(function);
                self.compile_expr_to_value(expr, &ignored, function)?;
                ignored.clear(function);
            }
            self.emit_compile_expr_to_packed_eq(operand, &packed, function)?;
            if let ExprIr::Void { expr } = &right.expr {
                let ignored = schema.reserve_value_local(function);
                self.compile_expr_to_value(expr, &ignored, function)?;
                ignored.clear(function);
            }
            match singleton {
                StrictSingleton::Null => packed.is_null_value(schema, function),
                StrictSingleton::Undefined => packed.is_undefined(schema, function),
            }
            packed.release(function);
            return Ok(true);
        }
        let left_value = schema.reserve_value_local(function);
        let right_value = schema.reserve_value_local(function);
        // A void operand may run arbitrary code or throw. Its singleton fact
        // describes only normal completion; retain both complete evaluations
        // in source order, including the usual abrupt-completion routing.
        self.compile_expr_to_value(left, &left_value, function)?;
        self.compile_expr_to_value(right, &right_value, function)?;
        let (singleton, value) = match plan {
            StrictSingletonComparison::Left(singleton) => (singleton, &right_value),
            StrictSingletonComparison::Right(singleton) => (singleton, &left_value),
        };
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(singleton.tag().tag()));
        function.instruction(&Instruction::I32Eq);
        right_value.clear(function);
        left_value.clear(function);
        Ok(true)
    }

    fn try_compile_number_literal_equality_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let (number, operand) = match (&left.expr, &right.expr) {
            (ExprIr::Number(bits), _) => (f64::from_bits(*bits), right),
            (_, ExprIr::Number(bits)) => (f64::from_bits(*bits), left),
            _ => return Ok(false),
        };
        // Only the nonliteral can have effects. Its live representation
        // decides the comparison even if a getter replaced the expected type.
        let schema = self.runtime_schema();
        if self.has_packed_operand(operand) {
            let packed = schema.reserve_eqref_local(function);
            self.emit_compile_expr_to_packed_eq(operand, &packed, function)?;
            let answer = schema.reserve_i32_local(function);
            let done = self.open_frame(ControlFrameKind::Block, function);
            let integer = number as i32;
            if f64::from(integer) == number && (-(1 << 30)..(1 << 30)).contains(&integer) {
                packed.load(function);
                function.instruction(&Instruction::I32Const(integer));
                function.instruction(&Instruction::RefI31);
                function.instruction(&Instruction::RefEq);
                answer.store(function);
                answer.load(function);
                self.emit_branch_if_to_target(done, function);
            } else {
                answer.set_constant(0, function);
            }
            // A boxed Number can still match, including -0 against i31 zero.
            // IEEE equality rejects NaN and treats both signed zeros alike.
            let boxed = packed.cast_or_branch::<BoxedNumber>(
                schema,
                self.local_branch_label(done),
                function,
            );
            schema
                .field(BoxedNumberSchema::BITS)
                .read_top(boxed, function);
            function.instruction(&Instruction::F64ReinterpretI64);
            function.instruction(&Instruction::F64Const(Ieee64::from(number)));
            function.instruction(&Instruction::F64Eq);
            answer.store(function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            answer.load(function);
            schema.release_i32_local(answer, function);
            packed.release(function);
        } else {
            let value = schema.reserve_value_local(function);
            self.compile_expr_to_value(operand, &value, function)?;
            self.emit_value_tag_is_i32(&value, WasmRuntimeValueTag::Number, function);
            value.scalar().load(function);
            function.instruction(&Instruction::F64ReinterpretI64);
            function.instruction(&Instruction::F64Const(Ieee64::from(number)));
            function.instruction(&Instruction::F64Eq);
            function.instruction(&Instruction::I32And);
            value.clear(function);
        }
        Ok(true)
    }

    /// IsLooselyEqual against `null`, `undefined` or `void` syntax: the other
    /// operand is equal exactly when it is undefined, null or an object with
    /// the [[IsHTMLDDA]] internal slot. No step converts either operand, so
    /// nothing is called.
    pub(super) fn try_compile_loose_nullish_comparison_i32(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some(plan) = StrictSingletonComparison::for_operands(left, right) else {
            return Ok(false);
        };
        let schema = self.runtime_schema();
        let left_value = schema.reserve_value_local(function);
        let right_value = schema.reserve_value_local(function);
        // Both operands are evaluated in source order, as above.
        self.compile_expr_to_value(left, &left_value, function)?;
        self.compile_expr_to_value(right, &right_value, function)?;
        let value = match plan {
            StrictSingletonComparison::Left(_) => &right_value,
            StrictSingletonComparison::Right(_) => &left_value,
        };
        self.compile_nullish_tagged_i32(value.tag(), function)?;
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::Else);
        self.emit_is_htmldda_function_i32(value, function)?;
        function.instruction(&Instruction::End);
        right_value.clear(function);
        left_value.clear(function);
        Ok(true)
    }
}
