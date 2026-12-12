//! Preserve the selected operand when a caller consumes an EqRef.
use super::*;
use crate::gc_types::EqRefLocal;

impl FunctionBuilder<'_> {
    pub(super) fn emit_packed_truthy_i32(&self, packed: &EqRefLocal, function: &mut Function) {
        let schema = self.runtime_schema();
        if let Some(base) = self
            .runtime_helper_base
            .filter(|base| base.has_local_value_conversions() && !self.inline_packed_conversion())
        {
            let _ = schema.call_helper(
                crate::runtime_helpers::ProgramEqTruthyArguments::new(packed),
                base,
                function,
            );
        } else {
            crate::gc_types::emit_packed_eq_truthy_i32(packed, self.has_bigint(), schema, function);
        }
    }

    /// Evaluate the left operand once. Only the right operand can inherit
    /// return position, so its caller supplies the continuation for that edge.
    pub(crate) fn compile_packed_short_circuit(
        &mut self,
        op: LogicalBinaryOp,
        lhs: &TypedExpr,
        function: &mut Function,
        evaluate_right: impl FnOnce(&mut Self, &mut Function) -> Result<(), EmitError>,
        keep_left: impl FnOnce(&mut Self, &EqRefLocal, &mut Function),
    ) -> Result<(), EmitError> {
        let left = self.runtime_schema().reserve_eqref_local(function);
        self.emit_compile_expr_to_packed_eq(lhs, &left, function)?;
        match op {
            LogicalBinaryOp::Coalesce => left.is_nullish(self.runtime_schema(), function),
            LogicalBinaryOp::And | LogicalBinaryOp::Or => {
                self.emit_packed_truthy_i32(&left, function);
                if op == LogicalBinaryOp::Or {
                    function.instruction(&Instruction::I32Eqz);
                }
            }
        }
        self.open_frame(ControlFrameKind::If, function);
        evaluate_right(self, function)?;
        function.instruction(&Instruction::Else);
        keep_left(self, &left, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        left.release(function);
        Ok(())
    }

    pub(crate) fn try_compile_packed_choice(
        &mut self,
        expr: &TypedExpr,
        destination: &EqRefLocal,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        match &expr.expr {
            ExprIr::LogicalShortCircuit { op, lhs, rhs } if self.has_packed_operand(lhs) => {
                self.compile_packed_short_circuit(
                    *op,
                    lhs,
                    function,
                    |builder, f| builder.emit_compile_expr_to_packed_eq(rhs, destination, f),
                    |_, left, f| destination.copy_from(left, f),
                )?;
            }
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.compile_truthy_i32(condition, function)?;
                self.open_frame(ControlFrameKind::If, function);
                self.emit_compile_expr_to_packed_eq(then_expr, destination, function)?;
                function.instruction(&Instruction::Else);
                self.emit_compile_expr_to_packed_eq(else_expr, destination, function)?;
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
