use super::*;

impl Audit<'_> {
    pub(super) fn block(&mut self, b: &BlockIr) -> bool {
        b.statements.iter().all(|s| self.statement(s))
    }

    fn binding(&mut self, name: &str, mode: BindingMode, init: &TypedExpr) -> bool {
        let origin = match &init.expr {
            ExprIr::ObjectLiteral(_) if mode == BindingMode::Const => Origin::Dictionary,
            ExprIr::Number(_) => Origin::Numeric,
            _ => Origin::Other,
        };
        self.record(name, origin);
        self.value(init)
    }

    fn vars(&mut self, vars: &[VarDeclaratorIr]) -> bool {
        vars.iter().all(|v| {
            self.written_names.insert(v.name.clone());
            self.record(&v.name, Origin::Other);
            v.init.as_ref().is_none_or(|v| self.value(v))
        })
    }

    pub(super) fn statement(&mut self, s: &StatementIr) -> bool {
        use StatementIr as S;
        match s {
            S::Empty | S::Break { .. } | S::Continue { .. } => true,
            S::Block(b) => self.block(b),
            S::LexicalBlock(stmts)
            | S::ParameterInitialization {
                statements: stmts, ..
            } => stmts.iter().all(|s| self.statement(s)),
            S::EmptyStatementCompletion(s) => self.statement(s.statement()),
            S::Lexical { mode, name, init } => self.binding(name, *mode, init),
            S::Var(vars) => self.vars(vars),
            S::Return(e) | S::Throw(e) | S::Expression(e) | S::DeclarationEvaluation(e) => {
                self.value(e)
            }
            S::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if !self.value(condition) {
                    return false;
                }
                let guarded_table_key =
                    super::expressions::constant_table_has_own_guard(condition)
                        .map(|(table, key)| (table.to_owned(), key.to_owned()));
                if let Some(pair) = guarded_table_key.clone() {
                    self.guarded_table_keys.push(pair);
                }
                let then_ok = self.guarded_return(condition, then_branch)
                    || self.statement(then_branch);
                if guarded_table_key.is_some() {
                    self.guarded_table_keys.pop();
                }
                then_ok && else_branch.as_deref().is_none_or(|s| self.statement(s))
            }
            S::For {
                init,
                test,
                update,
                body,
                ..
            } => {
                init.as_ref().is_none_or(|i| match i {
                    ForInitIr::Lexical { mode, name, init } => self.binding(name, *mode, init),
                    ForInitIr::Expression(e) => self.value(e),
                    ForInitIr::Var(vars) => self.vars(vars),
                    ForInitIr::LexicalBlock(_)
                    | ForInitIr::Statements(_)
                    | ForInitIr::SyncDisposable(_)
                    | ForInitIr::AsyncDisposable(_) => false,
                }) && test.as_ref().is_none_or(|e| self.value(e))
                    && update.as_ref().is_none_or(|e| self.value(e))
                    && self.statement(body)
            }
            S::While { condition, body } | S::DoWhile { condition, body } => {
                self.value(condition) && self.statement(body)
            }
            S::ForOfIterator {
                head:
                    ForOfIteratorHeadIr::Assignment {
                        binding,
                        async_plan: None,
                        ..
                    },
                iterable,
                body,
                ..
            } => {
                self.written_names.insert(binding.name.clone());
                self.record(&binding.name, Origin::Other);
                self.value(iterable) && self.statement(body)
            }
            S::TryCatch {
                try_block,
                catch_name,
                catch_source_name,
                catch_block,
                generator_plan: None,
                async_plan: None,
                ..
            } => {
                self.record(catch_name, Origin::Other);
                self.record(catch_source_name, Origin::Other);
                self.block(try_block) && self.block(catch_block)
            }
            // All unimplemented lifecycle owners (in particular class, with,
            // module and resumable plans) conservatively retain reflection.
            S::ModuleImportBinding(..)
            | S::ResumableClassDefinition(..)
            | S::ModuleUnitOnce { .. }
            | S::AnnexBFunctionCopy { .. }
            | S::SyncDisposableScope { .. }
            | S::AsyncDisposableScope { .. }
            | S::GeneratorYield { .. }
            | S::AsyncModuleInstantiation
            | S::AsyncAwait { .. }
            | S::OrdinaryGeneratorLoop(..)
            | S::AsyncGeneratorLoop(..)
            | S::OrdinaryGeneratorIf(..)
            | S::AsyncGeneratorIf(..)
            | S::OrdinaryGeneratorSwitch(..)
            | S::AsyncGeneratorSwitch(..)
            | S::OrdinaryGeneratorArrayDestructuring(..)
            | S::AsyncGeneratorArrayDestructuring(..)
            | S::AsyncFunctionArrayDestructuring(..)
            | S::OrdinaryGeneratorWith(..)
            | S::AsyncGeneratorWith(..)
            | S::AsyncFunctionWith(..)
            | S::AsyncGeneratorForIn(..)
            | S::AsyncGeneratorForOf(..)
            | S::AsyncGeneratorResourceScope(..)
            | S::AsyncGeneratorResourceRegistration(..)
            | S::ArrayDestructuringOperation(..)
            | S::GeneratorLoop { .. }
            | S::GeneratorIf { .. }
            | S::AsyncFunctionIf { .. }
            | S::AsyncFunctionWhile(..)
            | S::AsyncFunctionSwitch(..)
            | S::AsyncFunctionForOfIterator { .. }
            | S::GeneratorForOfIterator { .. }
            | S::ForInArray { .. }
            | S::ForInString { .. }
            | S::ForInObject { .. }
            | S::Switch { .. }
            | S::Labelled { .. }
            | S::Debugger
            | S::TryFinally { .. }
            | S::TryCatchFinally { .. }
            | S::ForOfIterator { .. }
            | S::TryCatch { .. } => false,
        }
    }

    // No effects intervene between the own-key test and building these plain
    // arguments. Property keys cannot execute source coercion hooks in the
    // admitted language. Both occurrences thus designate the same own data.
    fn guarded_return(&mut self, cond: &TypedExpr, then: &StatementIr) -> bool {
        let Some(("Object", "hasOwn", [target, key])) = super::expressions::namespace_call(cond)
        else {
            return false;
        };
        let (ExprIr::Identifier(target), ExprIr::Identifier(key)) = (&target.expr, &key.expr)
        else {
            return false;
        };
        let StatementIr::Return(returned) = then else {
            return false;
        };
        let ExprIr::CallIndirect {
            direct_eval: None,
            callee,
            this_arg: None,
            args,
            ..
        } = &returned.expr
        else {
            return false;
        };
        matches!(&callee.expr, ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name } if self.source_global(name))
            && args.iter().all(|arg| self.guarded_data(arg, target, key))
    }

    fn guarded_data(&self, expr: &TypedExpr, target: &str, key: &str) -> bool {
        match &expr.expr {
            ExprIr::Number(_)
            | ExprIr::String(_)
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Undefined => true,
            ExprIr::Identifier(name) => {
                name != LEXICAL_THIS_NAME && name != LEXICAL_NEW_TARGET_NAME
            }
            ExprIr::ObjectLiteral(properties) => properties.iter().all(|property| {
                let ObjectPropertyIr::Data {
                    key: name, value, ..
                } = property
                else {
                    return false;
                };
                self.definition_key(name) && self.guarded_data(value, target, key)
            }),
            ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } => {
                let [base, property] = operands.as_slice() else {
                    return false;
                };
                matches!(&base.expr, ExprIr::Identifier(name) if name == target)
                    && matches!(&property.expr, ExprIr::Identifier(name) if name == key)
            }
            _ => false,
        }
    }
}
