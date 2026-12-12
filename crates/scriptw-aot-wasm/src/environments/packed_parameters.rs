//! Keep fixed incoming lanes packed through forwarding, tests and record stores.
//! A single scalar consumer or write opts its parameter out. Unknown control
//! flow (including loops) keeps the original locals for the whole function.
use super::*;
use crate::function_entry::{plain_parameters_with_literal_defaults, LocalArgumentsArity};

const LANES: usize = LocalArgumentsArity::Extended.slot_count();

impl FunctionBuilder<'_> {
    pub(super) fn packed_parameters(&self) -> [bool; LANES] {
        if !self.uses_heap
            || !self.strict
            || self.params.is_empty()
            || self.has_body_chunk_plan()
            || self.is_body_chunk()
            || !self
                .current_function_meta()
                .is_some_and(|meta| meta.entry.local_arguments().is_some())
            || !plain_parameters_with_literal_defaults(self.params)
        {
            return [false; LANES];
        }
        let mut uses = ParameterUses {
            params: self.params,
            packed: [true; LANES],
        };
        if !uses.block(self.body) {
            return [false; LANES];
        }
        for (param, packed) in self.params.iter().zip(&mut uses.packed) {
            // A non-i31 literal would need a new box even on paths that
            // never read the default. Keep those initializers scalar.
            if let Some(TypedExpr {
                expr: ExprIr::Number(bits),
                ..
            }) = &param.default_init
            {
                let value = f64::from_bits(*bits);
                let smi = value as i32;
                *packed &=
                    f64::from(smi).to_bits() == *bits && (-(1 << 30)..(1 << 30)).contains(&smi);
            }
        }
        uses.packed
    }
}

struct ParameterUses<'a> {
    params: &'a [FunctionParamIr],
    packed: [bool; LANES],
}

impl ParameterUses<'_> {
    fn scalar(&mut self, name: &str) {
        if let Some(index) = self.params.iter().take(LANES).position(|p| p.name == name) {
            self.packed[index] = false;
        }
    }

    fn block(&mut self, body: &BlockIr) -> bool {
        body.statements.iter().all(|stmt| self.statement(stmt))
    }

    fn statement(&mut self, stmt: &StatementIr) -> bool {
        match stmt {
            StatementIr::Empty => true,
            StatementIr::Return(value) => self.expr(value, true),
            StatementIr::Expression(value)
            | StatementIr::DeclarationEvaluation(value)
            | StatementIr::Throw(value)
            | StatementIr::Lexical { init: value, .. } => self.expr(value, false),
            StatementIr::Var(declarations) => declarations.iter().all(|d| {
                self.scalar(&d.name);
                d.init.as_ref().is_none_or(|value| self.expr(value, false))
            }),
            StatementIr::Block(body) => self.block(body),
            StatementIr::LexicalBlock(stmts) => stmts.iter().all(|stmt| self.statement(stmt)),
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr(condition, true)
                    && self.statement(then_branch)
                    && else_branch
                        .as_deref()
                        .is_none_or(|stmt| self.statement(stmt))
            }
            StatementIr::TryCatch {
                try_block,
                catch_block,
                ..
            } => self.block(try_block) && self.block(catch_block),
            StatementIr::TryFinally {
                try_block,
                finally_block,
                ..
            } => self.block(try_block) && self.block(finally_block),
            StatementIr::TryCatchFinally {
                try_block,
                catch_block,
                finally_block,
                ..
            } => self.block(try_block) && self.block(catch_block) && self.block(finally_block),
            _ => false,
        }
    }

    fn key(&mut self, key: &PropertyKeyIr) -> bool {
        match key {
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => true,
            PropertyKeyIr::StringExpr(value) | PropertyKeyIr::ArrayIndex(value) => {
                self.expr(value, false)
            }
        }
    }

    fn args(&mut self, args: &[TypedExpr]) -> bool {
        args.iter().all(|arg| self.expr(arg, args.len() <= LANES))
    }

    fn equality(&mut self, lhs: &TypedExpr, rhs: &TypedExpr) -> bool {
        let singleton = |value: &TypedExpr| {
            matches!(
                value.expr,
                ExprIr::Null | ExprIr::Undefined | ExprIr::Void { .. }
            )
        };
        self.expr(lhs, singleton(rhs)) && self.expr(rhs, singleton(lhs))
    }

    fn expr(&mut self, value: &TypedExpr, packed: bool) -> bool {
        if let Some((base, name)) = crate::planning::static_member(value) {
            return self.expr(base, !matches!(name, "length" | "0"));
        }
        match &value.expr {
            ExprIr::Identifier(name) => {
                if !packed {
                    self.scalar(name);
                }
                true
            }
            ExprIr::This
            | ExprIr::NewTarget
            | ExprIr::Null
            | ExprIr::Undefined
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::String(_)
            | ExprIr::BigInt(_)
            | ExprIr::FunctionValue(_)
            | ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. } => true,
            ExprIr::AssignIdentifier { name, value }
            | ExprIr::CompoundAssignIdentifier { name, value, .. } => {
                self.scalar(name);
                self.expr(value, false)
            }
            ExprIr::UpdateIdentifier { name, .. } => {
                self.scalar(name);
                true
            }
            ExprIr::EnvironmentIdentifier(reference) => {
                self.scalar(&reference.name);
                match &reference.operation {
                    scriptw_ir::EnvironmentIdentifierOperationIr::Call {
                        args,
                        direct_eval: None,
                        ..
                    } => self.args(args),
                    scriptw_ir::EnvironmentIdentifierOperationIr::Call { .. } => false,
                    operation => operation
                        .operands()
                        .all(|operand| self.expr(operand, false)),
                }
            }
            // The compiler snapshots the receiver before a property lookup.
            // Its temporary uses ordinary locals. Scan the rest of the call
            // independently so unrelated forwarded parameters stay packed.
            ExprIr::MaterializeBinding { value, body, .. } => {
                self.expr(value, false) && self.expr(body, packed)
            }
            ExprIr::GuardedInlineCall(inline) => {
                self.expr(&inline.callee, false)
                    && inline
                        .parameters
                        .iter()
                        .all(|param| self.expr(&param.arg, false))
                    && self.args(&inline.fallback_args)
                    && inline.body.iter().all(|stmt| self.statement(stmt))
            }
            ExprIr::CallIndirect {
                callee,
                this_arg,
                args,
                direct_eval: None,
                ..
            } => {
                self.expr(callee, false)
                    && this_arg.as_deref().is_none_or(|arg| self.expr(arg, false))
                    && self.args(args)
            }
            ExprIr::CallNamed { name, args } => {
                self.scalar(name);
                name != "eval" && self.args(args)
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => self.expr(receiver, false) && self.key(key) && self.args(args),
            ExprIr::Construct { callee, args, .. } => self.expr(callee, false) && self.args(args),
            ExprIr::ForeignCall(call) => call.operands().iter().all(|arg| self.expr(arg, false)),
            ExprIr::PropertyRead { target, key } => self.expr(target, false) && self.key(key),
            ExprIr::PropertyWrite {
                target, key, value, ..
            } => self.expr(target, false) && self.key(key) && self.expr(value, true),
            ExprIr::OrdinaryPropertyAssignment(write) => {
                self.expr(write.base_and_receiver(), false)
                    && self.key(write.referenced_name())
                    && self.expr(write.rhs(), true)
            }
            ExprIr::ObjectLiteral(fields) => fields.iter().all(|field| match field {
                ObjectPropertyIr::Data { value, .. } => self.expr(value, true),
                _ => false,
            }),
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.expr(condition, true)
                    && self.expr(then_expr, packed)
                    && self.expr(else_expr, packed)
            }
            ExprIr::LogicalNot { expr } => self.expr(expr, true),
            ExprIr::LogicalShortCircuit { lhs, rhs, .. } => {
                self.expr(lhs, true) && self.expr(rhs, packed)
            }
            ExprIr::StrictEquality { lhs, rhs, .. } => self.equality(lhs, rhs),
            ExprIr::SpecOperation {
                operation: SpecOperationIr::StrictEqualityComparison,
                operands,
            } => matches!(operands.as_slice(), [lhs, rhs] if self.equality(lhs, rhs)),
            ExprIr::SpecOperation { operands, .. } => {
                operands.iter().all(|operand| self.expr(operand, false))
            }
            ExprIr::TypeOf { expr }
            | ExprIr::Void { expr }
            | ExprIr::UnaryPlus { expr }
            | ExprIr::UnaryMinusNumeric { expr }
            | ExprIr::UnaryBitwiseNumeric { expr, .. } => self.expr(expr, false),
            ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BitwiseNumeric { lhs, rhs, .. }
            | ExprIr::CompareNumber { lhs, rhs, .. }
            | ExprIr::CompareValue { lhs, rhs, .. }
            | ExprIr::LooseEquality { lhs, rhs, .. }
            | ExprIr::StringConcat { lhs, rhs } => self.expr(lhs, false) && self.expr(rhs, false),
            _ => false,
        }
    }
}
