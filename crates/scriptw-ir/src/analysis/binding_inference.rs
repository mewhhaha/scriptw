//! Immutable source-order lookup recipes shared by every lowering context.
//!
//! Only structural lookup is indexed. Initializer/class facts still depend on
//! the current signatures and flow, and are evaluated by the current lowerer.
use super::*;
use boa_ast::visitor::{VisitWith, Visitor};
use std::ops::ControlFlow;

#[derive(Debug, Clone, Copy)]
pub(crate) enum BindingInferenceRecipe<'a> {
    Initializer(Option<&'a Expression>),
    Class(&'a ClassDeclaration),
    ForInKey,
}

#[derive(Debug, Default)]
struct BindingRecipes<'a>(BTreeMap<String, Vec<BindingInferenceRecipe<'a>>>);

#[derive(Debug, Clone)]
pub(crate) struct OwnerBindingInference<'a> {
    owners: Arc<BTreeMap<String, BindingRecipes<'a>>>,
    /// Direct `const x = <expr>` initializers in non-module function
    /// activation statement lists and nested lexical blocks, keyed by
    /// `(owner_id, storage_name)`.
    ///
    /// Activation bindings use their bare identifier spelling; block bindings
    /// use `scoped_lexical_binding_storage_name(&name, ident.span())`, so keys
    /// cannot collide across sibling or nested blocks.
    direct_const_initializers: Arc<BTreeMap<(String, String), &'a Expression>>,
}

impl<'a> OwnerBindingInference<'a> {
    pub(crate) fn collect(
        script: &'a [StatementListItem],
        functions: &BTreeMap<FunctionId, FunctionPlan<'a>>,
        interner: &Interner,
    ) -> Self {
        let mut owners = BTreeMap::new();
        let mut recipes = BindingRecipes::default();
        recipes.items(script, interner);
        owners.insert(SCRIPT_OWNER_ID.to_owned(), recipes);
        let mut direct_const_initializers = BTreeMap::new();
        for (id, plan) in functions {
            let mut recipes = BindingRecipes::default();
            recipes.items(plan.body.statements(), interner);
            owners.insert(id.clone(), recipes);
            if !matches!(
                plan.protocol,
                FunctionProtocolIr::ModuleActivation | FunctionProtocolIr::AsyncModuleActivation
            ) {
                collect_direct_const_initializers(
                    id,
                    plan.body.statements(),
                    interner,
                    &mut direct_const_initializers,
                );
            }
        }
        Self {
            owners: Arc::new(owners),
            direct_const_initializers: Arc::new(direct_const_initializers),
        }
    }

    pub(crate) fn recipes(
        &self,
        owner: &str,
        name: &str,
    ) -> impl Iterator<Item = BindingInferenceRecipe<'a>> + '_ {
        self.owners
            .get(owner)
            .and_then(|owner| owner.0.get(name))
            .into_iter()
            .flatten()
            .copied()
    }

    pub(crate) fn direct_const_initializer(
        &self,
        owner: &str,
        storage_name: &str,
    ) -> Option<&'a Expression> {
        self.direct_const_initializers
            .get(&(owner.to_owned(), storage_name.to_owned()))
            .copied()
    }
}

fn record_direct_const_declarations<'a>(
    owner_id: &str,
    items: &'a [StatementListItem],
    scoped_block: bool,
    interner: &Interner,
    out: &mut BTreeMap<(String, String), &'a Expression>,
) {
    for item in items {
        let StatementListItem::Declaration(declaration) = item else {
            continue;
        };
        let Declaration::Lexical(LexicalDeclaration::Const(list)) = declaration.as_ref() else {
            continue;
        };
        for variable in list.as_ref() {
            let Binding::Identifier(identifier) = variable.binding() else {
                continue;
            };
            let Some(init) = variable.init() else {
                continue;
            };
            let name = interner.resolve_expect(identifier.sym()).to_string();
            let storage_name = if scoped_block {
                scoped_lexical_binding_storage_name(&name, identifier.span())
            } else {
                name
            };
            out.insert((owner_id.to_owned(), storage_name), init);
        }
    }
}

struct DirectConstBlockCollector<'a, 'b> {
    owner_id: &'b str,
    interner: &'b Interner,
    out: &'b mut BTreeMap<(String, String), &'a Expression>,
}

impl<'a> Visitor<'a> for DirectConstBlockCollector<'a, '_> {
    type BreakTy = ();

    fn visit_block(&mut self, node: &'a Block) -> ControlFlow<Self::BreakTy> {
        record_direct_const_declarations(
            self.owner_id,
            node.statement_list().statements(),
            true,
            self.interner,
            self.out,
        );
        node.visit_with(self)
    }

    fn visit_function_declaration(
        &mut self,
        _: &'a FunctionDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_function_expression(
        &mut self,
        _: &'a FunctionExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_arrow_function(&mut self, _: &'a ArrowFunction) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_function_declaration(
        &mut self,
        _: &'a AsyncFunctionDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_function_expression(
        &mut self,
        _: &'a AsyncFunctionExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_arrow_function(
        &mut self,
        _: &'a AsyncArrowFunction,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_generator_declaration(
        &mut self,
        _: &'a GeneratorDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_generator_expression(
        &mut self,
        _: &'a GeneratorExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_generator_declaration(
        &mut self,
        _: &'a AsyncGeneratorDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_generator_expression(
        &mut self,
        _: &'a AsyncGeneratorExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_object_method_definition(
        &mut self,
        _: &'a ObjectMethodDefinition,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_class_declaration(&mut self, _: &'a ClassDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_class_expression(&mut self, _: &'a ClassExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
}

fn collect_direct_const_initializers<'a>(
    owner_id: &str,
    items: &'a [StatementListItem],
    interner: &Interner,
    out: &mut BTreeMap<(String, String), &'a Expression>,
) {
    record_direct_const_declarations(owner_id, items, false, interner, out);
    let mut collector = DirectConstBlockCollector {
        owner_id,
        interner,
        out,
    };
    for item in items {
        let _ = collector.visit_statement_list_item(item);
    }
}

impl<'a> BindingRecipes<'a> {
    fn push(&mut self, name: String, recipe: BindingInferenceRecipe<'a>) {
        self.0.entry(name).or_default().push(recipe);
    }

    fn variables(&mut self, variables: &'a [Variable], interner: &Interner) {
        // The original declaration lookup stops at its first matching binding,
        // including when that initializer has no static fact. Later statements
        // remain candidates, but a duplicate within this declaration does not.
        let mut seen = BTreeSet::new();
        for variable in variables {
            if let Binding::Identifier(identifier) = variable.binding() {
                let name = interner.resolve_expect(identifier.sym());
                let spelling = name.utf8().map_or_else(
                    || std::borrow::Cow::Owned(name.to_string()),
                    std::borrow::Cow::Borrowed,
                );
                if variables.len() == 1 || seen.insert(spelling.clone()) {
                    self.push(
                        spelling.into_owned(),
                        BindingInferenceRecipe::Initializer(variable.init()),
                    );
                }
            }
        }
    }

    fn items(&mut self, items: &'a [StatementListItem], interner: &Interner) {
        for item in items {
            match item {
                StatementListItem::Statement(statement) => self.statement(statement, interner),
                StatementListItem::Declaration(declaration) => match declaration.as_ref() {
                    Declaration::Lexical(lexical) => match lexical {
                        LexicalDeclaration::Let(list) | LexicalDeclaration::Const(list) => {
                            self.variables(list.as_ref(), interner)
                        }
                        LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_) => {}
                    },
                    Declaration::ClassDeclaration(class) => self.push(
                        interner.resolve_expect(class.name().sym()).to_string(),
                        BindingInferenceRecipe::Class(class),
                    ),
                    Declaration::FunctionDeclaration(_)
                    | Declaration::GeneratorDeclaration(_)
                    | Declaration::AsyncFunctionDeclaration(_)
                    | Declaration::AsyncGeneratorDeclaration(_) => {}
                },
            }
        }
    }

    fn statement(&mut self, statement: &'a Statement, interner: &Interner) {
        match statement {
            Statement::Var(var) => self.variables(var.0.as_ref(), interner),
            Statement::Block(block) => self.items(block.statement_list().statements(), interner),
            Statement::If(branch) => {
                self.statement(branch.body(), interner);
                if let Some(otherwise) = branch.else_node() {
                    self.statement(otherwise, interner);
                }
            }
            Statement::WhileLoop(loop_) => self.statement(loop_.body(), interner),
            Statement::DoWhileLoop(loop_) => self.statement(loop_.body(), interner),
            Statement::ForLoop(loop_) => {
                if let Some(ForLoopInitializer::Var(var)) = loop_.init() {
                    self.variables(var.0.as_ref(), interner);
                }
                self.statement(loop_.body(), interner);
            }
            Statement::ForInLoop(loop_) => {
                let key = match loop_.initializer() {
                    IterableLoopInitializer::Identifier(identifier) => Some(identifier),
                    IterableLoopInitializer::Var(variable) => match variable.binding() {
                        Binding::Identifier(identifier) => Some(identifier),
                        Binding::Pattern(_) => None,
                    },
                    IterableLoopInitializer::Access(_)
                    | IterableLoopInitializer::WebCompatCall(_)
                    | IterableLoopInitializer::Let(_)
                    | IterableLoopInitializer::Const(_)
                    | IterableLoopInitializer::Using(_)
                    | IterableLoopInitializer::AwaitUsing(_)
                    | IterableLoopInitializer::Pattern(_) => None,
                };
                if let Some(key) = key {
                    self.push(
                        interner.resolve_expect(key.sym()).to_string(),
                        BindingInferenceRecipe::ForInKey,
                    );
                }
                self.statement(loop_.body(), interner);
            }
            Statement::Switch(switch) => {
                for case in switch.cases() {
                    self.items(case.body().statements(), interner);
                }
            }
            Statement::Labelled(labelled) => {
                if let Some(statement) = labelled_base_statement(labelled) {
                    self.statement(statement, interner);
                }
            }
            Statement::Expression(_)
            | Statement::Empty
            | Statement::Break(_)
            | Statement::Continue(_)
            | Statement::Debugger
            | Statement::ForOfLoop(_)
            | Statement::Return(_)
            | Statement::Throw(_)
            | Statement::Try(_)
            | Statement::With(_) => {}
        }
    }
}
