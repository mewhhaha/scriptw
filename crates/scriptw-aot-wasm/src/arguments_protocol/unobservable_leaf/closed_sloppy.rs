//! A closed synchronous body cannot observe its own call boundary. In
//! particular, a local read never consults an Object Environment and only
//! structurally primitive operands may reach a coercing operation.

use super::*;
use scriptw_ir::{BlockIr, ForInitIr, SpecOperationIr, VarDeclaratorIr};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Primitive,
    Any,
}

impl Value {
    fn both(self, other: Self) -> Self {
        if self == Self::Primitive && other == Self::Primitive {
            Self::Primitive
        } else {
            Self::Any
        }
    }

    fn primitive(self) -> Option<Self> {
        (self == Self::Primitive).then_some(self)
    }
}

#[derive(Clone)]
struct Bindings<'a>(BTreeMap<&'a str, Value>);

pub(super) fn admits(function: &FunctionIr) -> bool {
    let mut bindings = Bindings(
        function
            .params
            .iter()
            .map(|parameter| (parameter.name.as_str(), Value::Any))
            .collect(),
    );
    bindings.block(&function.body, true).is_some()
}

impl<'a> Bindings<'a> {
    fn block(&mut self, block: &'a BlockIr, root: bool) -> Option<()> {
        if block.lexical_environment.is_some() {
            return None;
        }
        self.statements(&block.statements, root)
    }

    fn statements(&mut self, statements: &'a [StatementIr], root: bool) -> Option<()> {
        for statement in statements {
            self.statement(statement, root)?;
        }
        Some(())
    }

    fn statement(&mut self, statement: &'a StatementIr, root: bool) -> Option<()> {
        match statement {
            StatementIr::Empty | StatementIr::Break { .. } | StatementIr::Continue { .. } => {}
            StatementIr::Expression(value)
            | StatementIr::DeclarationEvaluation(value)
            | StatementIr::Return(value)
            | StatementIr::Throw(value) => {
                self.expression(value)?;
            }
            StatementIr::Block(block) => self.clone().block(block, false)?,
            StatementIr::LexicalBlock(statements) => self.statements(statements, root)?,
            StatementIr::Lexical { name, init, .. } => self.lexical(name, init)?,
            StatementIr::Var(declarations) if root => self.vars(declarations)?,
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition)?;
                self.clone().statement(then_branch, false)?;
                if let Some(alternate) = else_branch {
                    self.clone().statement(alternate, false)?;
                }
            }
            StatementIr::While { condition, body } | StatementIr::DoWhile { condition, body } => {
                self.expression(condition)?;
                self.clone().statement(body, false)?;
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                lexical_environment: None,
            } => {
                if let Some(ForInitIr::Var(declarations)) = init {
                    if !root {
                        return None;
                    }
                    // This initializer executes before the first test, and
                    // its var bindings remain visible after the loop.
                    self.vars(declarations)?;
                }
                let mut scope = self.clone();
                match init {
                    Some(ForInitIr::Lexical { name, init, .. }) => scope.lexical(name, init)?,
                    Some(ForInitIr::Expression(value)) => {
                        scope.expression(value)?;
                    }
                    Some(ForInitIr::Var(_)) | None => {}
                    _ => return None,
                }
                for value in test.iter().chain(update) {
                    scope.expression(value)?;
                }
                scope.statement(body, false)?;
            }
            _ => return None,
        }
        Some(())
    }

    fn lexical(&mut self, name: &'a str, init: &'a TypedExpr) -> Option<()> {
        let value = self.expression(init)?;
        // A familiar storage name may alias another scope's binding. Keep
        // this proof confined to declarations with distinct storage names.
        if self.0.insert(name, value).is_some() {
            return None;
        }
        Some(())
    }

    fn vars(&mut self, declarations: &'a [VarDeclaratorIr]) -> Option<()> {
        for declaration in declarations {
            match (&declaration.init, self.0.get(declaration.name.as_str())) {
                (Some(value), Some(_)) => {
                    self.write(&declaration.name, self.expression(value)?)?;
                }
                (Some(value), None) => {
                    let value = self.expression(value)?;
                    self.0.insert(&declaration.name, value);
                }
                (None, _) => {
                    self.0.entry(&declaration.name).or_insert(Value::Primitive);
                }
            }
        }
        Some(())
    }

    fn write(&self, name: &str, value: Value) -> Option<Value> {
        // An admitted assignment maintains the primitive invariant even
        // across a branch or a loop backedge. Unknown bindings stay unknown.
        match self.0.get(name)? {
            Value::Primitive => value.primitive(),
            Value::Any => Some(value),
        }
    }

    fn expression(&self, value: &TypedExpr) -> Option<Value> {
        use ExprIr::*;
        Some(match &value.expr {
            Undefined | ArrayHole | Null | Boolean(_) | Number(_) | BigInt(_) | String(_)
            | WellKnownSymbol(_) => Value::Primitive,
            Identifier(name) => *self.0.get(name.as_str())?,
            AssignIdentifier { name, value } => self.write(name, self.expression(value)?)?,
            UpdateIdentifier { name, .. } => self.0.get(name.as_str())?.primitive()?,
            CompoundAssignIdentifier { name, value, .. } => {
                self.0.get(name.as_str())?.primitive()?;
                self.expression(value)?.primitive()?
            }
            StrictEquality { lhs, rhs, .. } => {
                self.expression(lhs)?;
                self.expression(rhs)?;
                Value::Primitive
            }
            BinaryNumber { lhs, rhs, .. }
            | CoerciveBinaryNumber { lhs, rhs, .. }
            | CoerciveAdd { lhs, rhs }
            | StringConcat { lhs, rhs }
            | BitwiseNumeric { lhs, rhs, .. }
            | CompareNumber { lhs, rhs, .. }
            | CompareValue { lhs, rhs, .. }
            | LooseEquality { lhs, rhs, .. } => self
                .expression(lhs)?
                .both(self.expression(rhs)?)
                .primitive()?,
            UnaryPlus { expr } | UnaryMinusNumeric { expr } | UnaryBitwiseNumeric { expr, .. } => {
                self.expression(expr)?.primitive()?
            }
            LogicalNot { expr } | Void { expr } | TypeOf { expr } => {
                self.expression(expr)?;
                Value::Primitive
            }
            LogicalShortCircuit { lhs, rhs, .. } => {
                self.expression(lhs)?.both(self.expression(rhs)?)
            }
            Comma { lhs, rhs } => {
                self.expression(lhs)?;
                self.expression(rhs)?
            }
            Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.expression(condition)?;
                self.expression(then_expr)?
                    .both(self.expression(else_expr)?)
            }
            ArrayLiteral(elements) => {
                for element in elements {
                    self.expression(element)?;
                }
                Value::Any
            }
            ObjectLiteral(properties) => {
                self.data_properties(properties, None)?;
                Value::Any
            }
            PropertyRead { target, key } => {
                let ObjectLiteral(properties) = &target.expr else {
                    return None;
                };
                // This exact fresh literal must own the static key as data.
                // With no computed keys, spreads or accessors none of the
                // initializers can expose the receiver before the read.
                self.data_properties(properties, Some(key.static_name()?))??
            }
            SpecOperation {
                operation:
                    SpecOperationIr::IsCallable
                    | SpecOperationIr::IsConstructor
                    | SpecOperationIr::SameValue
                    | SpecOperationIr::SameValueZero
                    | SpecOperationIr::StrictEqualityComparison,
                operands,
            } => {
                for operand in operands {
                    self.expression(operand)?;
                }
                Value::Primitive
            }
            // Includes all source calls, dynamic References, nonliteral
            // property access, callouts, eval, function creation and this.
            _ => return None,
        })
    }

    fn data_properties(
        &self,
        properties: &[ObjectPropertyIr],
        selected: Option<&str>,
    ) -> Option<Option<Value>> {
        let mut result = None;
        for property in properties {
            let (key, value) = match property {
                ObjectPropertyIr::Data { key, value, .. }
                | ObjectPropertyIr::NonEnumerableData { key, value } => (key, value),
                _ => return None,
            };
            let kind = self.expression(value)?;
            if selected == Some(key.as_str()) {
                result = Some(kind);
            }
        }
        Some(result)
    }
}
