use super::*;

fn global(e: &TypedExpr) -> Option<&str> {
    match &e.expr {
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } => Some(name),
        _ => None,
    }
}

fn member(e: &TypedExpr) -> Option<(&TypedExpr, &str)> {
    match &e.expr {
        ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::StaticString(key),
        } => Some((target, key)),
        ExprIr::SpecOperation {
            operation: SpecOperationIr::GetV,
            operands,
        } => match operands.as_slice() {
            [target, TypedExpr {
                expr: ExprIr::String(key),
                ..
            }] => Some((target, key)),
            _ => None,
        },
        _ => None,
    }
}

// Lowering evaluates a method base once and retains the identical receiver
// for [[Call]]. The namespace object itself must never escape as data.
pub(super) fn namespace_call(e: &TypedExpr) -> Option<(&str, &str, &[TypedExpr])> {
    let ExprIr::MaterializeBinding { name, value, body } = &e.expr else {
        return None;
    };
    let namespace = global(value)?;
    let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(this),
        args,
        ..
    } = &body.expr
    else {
        return None;
    };
    let (base, key) = member(callee)?;
    matches!((&base.expr,&this.expr), (ExprIr::Identifier(a),ExprIr::Identifier(b)) if a==name && b==name)
        .then_some((namespace,key,args))
}

pub(super) fn constant_table_has_own_guard(e: &TypedExpr) -> Option<(&str, &str)> {
    let lookup = match &e.expr {
        ExprIr::MaterializeBinding { name, value, body } => {
            if global(value) != Some("Object") {
                return None;
            }
            let ExprIr::ConstantTableLookup(lookup) = &body.expr else {
                return None;
            };
            let ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &lookup.kind
            else {
                return None;
            };
            let (base, key) = member(callee)?;
            if key != "hasOwn"
                || !matches!(
                    (&base.expr, &object_receiver.expr),
                    (ExprIr::Identifier(a), ExprIr::Identifier(b)) if a == name && b == name
                )
            {
                return None;
            }
            lookup
        }
        ExprIr::ConstantTableLookup(lookup) => {
            let ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &lookup.kind
            else {
                return None;
            };
            let (base, key) = member(callee)?;
            if key != "hasOwn"
                || global(base) != Some("Object")
                || global(object_receiver) != Some("Object")
            {
                return None;
            }
            lookup
        }
        _ => return None,
    };
    let ExprIr::Identifier(key_name) = &lookup.key.expr else {
        return None;
    };
    Some((lookup.table_binding.as_str(), key_name.as_str()))
}

#[derive(Copy, Clone)]
enum ReadUse {
    Value,
    PrimitiveConsumer,
}

impl Audit<'_> {
    fn intact_global(&mut self, name: &str) -> bool {
        self.intrinsic_reads.insert(name.to_owned());
        !self
            .script
            .global_bindings
            .lexical_bindings()
            .contains_key(name)
            && self
                .script
                .global_bindings
                .get(name)
                .is_none_or(|b| !b.declarations.is_declared())
    }

    fn dictionary(&mut self, e: &TypedExpr) -> bool {
        match &e.expr {
            ExprIr::ObjectLiteral(_) => self.value(e),
            ExprIr::Identifier(name) => self.require(name, Origin::Dictionary),
            _ => false,
        }
    }

    fn namespace(&mut self, base: &str, key: &str, args: &[TypedExpr]) -> bool {
        self.intact_global(base)
            && match (base, key, args) {
                ("Object", "hasOwn", [target, key]) => {
                    self.dictionary(target)
                        && !matches!(&key.expr,ExprIr::String(s) if matches!(s.as_str(),"caller"|"arguments"))
                        && self.value(key)
                }
                ("Array", "isArray", [_])
                | ("Date", "now", [])
                | ("JSON", "parse" | "stringify", [_])
                | ("Number", "isInteger" | "isFinite", [_])
                | ("Math", "floor", [_])
                | ("Math", "min" | "max", _) => args.iter().all(|v| self.value(v)),
                _ => false,
            }
    }

    // Only the enumerated instance operations of the admitted data types
    // can enter this way. In particular no generic descriptor, apply,
    // construction, property-key callback or prototype-manipulation builtin.
    fn method(&mut self, receiver: &TypedExpr, name: &str, args: &[TypedExpr]) -> bool {
        let admitted = match name {
            "sort" | "trim" | "toLowerCase" => args.is_empty(),
            "join" | "get" | "find" | "map" | "filter" | "indexOf" | "endsWith" | "split" => {
                args.len() == 1
            }
            "set" | "reduce" => args.len() == 2,
            "slice" => args.len() <= 2,
            "push" => true,
            _ => false,
        };
        admitted && self.value(receiver) && args.iter().all(|a| self.value(a))
    }

    fn read_key(&mut self, target: &TypedExpr, key: &TypedExpr, usage: ReadUse) -> bool {
        if let ExprIr::String(name) = &key.expr {
            return self.data_key(name) && self.value(target);
        }
        let numeric = matches!(
            &key.expr,
            ExprIr::Number(_)
                | ExprIr::UnaryPlus { .. }
                | ExprIr::UnaryMinusNumeric { .. }
                | ExprIr::CoerciveBinaryNumber {
                    op: ArithmeticBinaryOp::Mod,
                    ..
                }
                | ExprIr::BinaryNumber {
                    op: ArithmeticBinaryOp::Mod
                        | ArithmeticBinaryOp::Mul
                        | ArithmeticBinaryOp::Div
                        | ArithmeticBinaryOp::Exp
                        | ArithmeticBinaryOp::Sub,
                    ..
                }
        );
        if numeric {
            return self.value(target) && self.value(key);
        }
        if matches!(usage, ReadUse::PrimitiveConsumer)
            && matches!(
                &target.expr,
                ExprIr::ObjectLiteral(_) | ExprIr::Identifier(_)
            )
        {
            return self.dictionary(target) && self.value(key);
        }
        matches!(&key.expr,ExprIr::Identifier(name) if self.require(name,Origin::Numeric))
            && self.value(target)
    }

    fn read_property(&mut self, target: &TypedExpr, key: &PropertyKeyIr, usage: ReadUse) -> bool {
        match key {
            PropertyKeyIr::StaticString(name) => self.data_key(name) && self.value(target),
            PropertyKeyIr::ArrayLength => self.value(target),
            PropertyKeyIr::StringExpr(key) | PropertyKeyIr::ArrayIndex(key) => {
                self.read_key(target, key, usage)
            }
        }
    }

    fn consumed_primitive(&mut self, e: &TypedExpr) -> bool {
        match &e.expr {
            ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } => {
                matches!(operands.as_slice(),[t,k] if self.read_key(t, k, ReadUse::PrimitiveConsumer))
            }
            ExprIr::PropertyRead { target, key } => {
                self.read_property(target, key, ReadUse::PrimitiveConsumer)
            }
            ExprIr::ConstantTableLookup(lookup)
                if matches!(lookup.kind, ConstantTableLookupKindIr::Get) =>
            {
                lookup
                    .entries
                    .iter()
                    .all(|(k, v)| self.definition_key(k) && self.value(v))
                    && self.value(&lookup.key)
            }
            _ => self.value(e),
        }
    }

    fn indirect_call(
        &mut self,
        callee: &TypedExpr,
        this_arg: Option<&TypedExpr>,
        args: &[TypedExpr],
    ) -> bool {
        if let Some(name) = global(callee) {
            if matches!(name, "print" | "Number" | "String" | "decodeURIComponent")
                && self.intact_global(name)
            {
                return this_arg.is_none() && args.iter().all(|arg| self.consumed_primitive(arg));
            }
        }
        if let Some((base, key)) = member(callee) {
            let Some(TypedExpr {
                expr: ExprIr::Identifier(receiver),
                ..
            }) = this_arg
            else {
                return false;
            };
            return matches!(&base.expr, ExprIr::Identifier(name) if name == receiver)
                && self.method(base, key, args);
        }
        this_arg.is_none() && self.value(callee) && args.iter().all(|arg| self.value(arg))
    }

    fn assignment(&mut self, op: &OrdinaryPropertyAssignmentIr) -> bool {
        let PropertyKeyIr::StaticString(key) = op.referenced_name() else {
            return false;
        };
        self.written_names.insert(key.clone());
        self.definition_key(key)
            && !key.starts_with(|c: char| c.is_ascii_digit())
            && key != "length"
            && self.value(op.base_and_receiver())
            && self.value(op.rhs())
    }

    pub(super) fn value(&mut self, e: &TypedExpr) -> bool {
        use ExprIr as E;
        match &e.expr {
            E::Number(_)
            | E::String(_)
            | E::Null
            | E::Undefined
            | E::Boolean(_)
            | E::ArrayHole
            | E::Arguments => true,
            E::FunctionValue(id) => self.script.functions.iter().any(|f| f.id == *id),
            E::Identifier(name) => !matches!(
                name.as_str(),
                "eval"
                    | "Function"
                    | "Proxy"
                    | "AsyncFunction"
                    | "GeneratorFunction"
                    | LEXICAL_THIS_NAME
                    | LEXICAL_NEW_TARGET_NAME
            ),
            E::GlobalIdentifierRead { name } | E::GlobalPropertyRead { name } => {
                self.source_global(name)
                    || self
                        .script
                        .global_bindings
                        .lexical_bindings()
                        .contains_key(name)
            }
            E::ArrayLiteral(elements) => elements.iter().all(|v| self.value(v)),
            E::ObjectLiteral(properties) => properties.iter().all(|property| {
                let ObjectPropertyIr::Data { key, value, .. } = property else {
                    return false;
                };
                self.definition_key(key) && self.value(value)
            }),
            E::MaterializeBinding { name, value, body } => {
                self.record(name, Origin::Other);
                if let Some((namespace, key, args)) = namespace_call(e) {
                    self.namespace(namespace, key, args)
                } else if let ExprIr::JsonStringifyPlainObject(json) = &body.expr {
                    global(value) == Some("JSON")
                        && member(&json.callee).is_some_and(|(base, key)| {
                            key == "stringify"
                                && matches!(
                                    (&base.expr, &json.json_receiver.expr),
                                    (ExprIr::Identifier(a), ExprIr::Identifier(b))
                                        if a == name && b == name
                                )
                        })
                        && self.intact_global("JSON")
                        && json
                            .entries
                            .iter()
                            .all(|(k, v)| self.definition_key(k) && self.value(v))
                } else if let ExprIr::ConstantTableLookup(lookup) = &body.expr {
                    let ConstantTableLookupKindIr::HasOwn {
                        callee,
                        object_receiver,
                    } = &lookup.kind
                    else {
                        return false;
                    };
                    global(value) == Some("Object")
                        && member(callee).is_some_and(|(base, key)| {
                            key == "hasOwn"
                                && matches!(
                                    (&base.expr, &object_receiver.expr),
                                    (ExprIr::Identifier(a), ExprIr::Identifier(b))
                                        if a == name && b == name
                                )
                        })
                        && self.intact_global("Object")
                        && !matches!(
                            &lookup.key.expr,
                            ExprIr::String(s) if matches!(s.as_str(), "caller" | "arguments")
                        )
                        && self.value(&lookup.key)
                        && lookup
                            .entries
                            .iter()
                            .all(|(k, v)| self.definition_key(k) && self.value(v))
                } else {
                    self.value(value) && self.value(body)
                }
            }
            E::AssignIdentifier { name, value } => {
                self.written_names.insert(name.clone());
                self.record(name, Origin::Other);
                self.value(value)
            }
            E::UpdateIdentifier { name, .. } => {
                self.written_names.insert(name.clone());
                self.record(name, Origin::Numeric);
                true
            }
            E::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } => {
                matches!(operands.as_slice(), [target,key] if self.read_key(target, key, ReadUse::Value))
            }
            E::SpecOperation {
                operation: SpecOperationIr::StrictEqualityComparison,
                operands,
            } => operands.iter().all(|operand| self.value(operand)),
            E::PropertyRead { target, key } => self.read_property(target, key, ReadUse::Value),
            E::OrdinaryPropertyAssignment(op) => self.assignment(op),
            E::CallIndirect {
                direct_eval: None,
                callee,
                this_arg,
                args,
                ..
            } => self.indirect_call(callee, this_arg.as_deref(), args),
            E::Construct { callee, args, .. } => {
                global(callee) == Some("Map") && self.intact_global("Map") && args.is_empty()
            }
            E::CoerciveBinaryNumber {
                op:
                    ArithmeticBinaryOp::Mul
                    | ArithmeticBinaryOp::Mod
                    | ArithmeticBinaryOp::Sub
                    | ArithmeticBinaryOp::Div
                    | ArithmeticBinaryOp::Exp,
                lhs,
                rhs,
            }
            | E::BinaryNumber { lhs, rhs, .. } => {
                self.consumed_primitive(lhs) && self.consumed_primitive(rhs)
            }
            E::CoerciveBinaryNumber {
                op: ArithmeticBinaryOp::Add,
                lhs,
                rhs,
            }
            | E::CompareValue { lhs, rhs, .. }
            | E::CompareNumber { lhs, rhs, .. }
            | E::CoerciveAdd { lhs, rhs }
            | E::StringConcat { lhs, rhs }
            | E::StrictEquality { lhs, rhs, .. }
            | E::LogicalShortCircuit { lhs, rhs, .. }
            | E::Comma { lhs, rhs } => self.value(lhs) && self.value(rhs),
            E::LogicalNot { expr }
            | E::Void { expr }
            | E::TypeOf { expr }
            | E::UnaryPlus { expr }
            | E::UnaryMinusNumeric { expr } => self.value(expr),
            E::Conditional {
                condition,
                then_expr,
                else_expr,
            } => self.value(condition) && self.value(then_expr) && self.value(else_expr),
            E::GuardedInlineCall(inline) => {
                self.record(&inline.result_binding, Origin::Other);
                ((inline.direct && matches!(inline.callee.expr, ExprIr::Undefined))
                    || self.value(&inline.callee))
                    && inline.parameters.iter().all(|param| {
                        self.record(&param.binding, Origin::Other);
                        self.value(&param.arg)
                    })
                    && inline.fallback_args.iter().all(|arg| self.value(arg))
                    && inline.body.iter().all(|stmt| self.statement(stmt))
            }
            E::JsonStringifyPlainObject(json) => {
                member(&json.callee).is_some_and(|(base, key)| {
                    key == "stringify"
                        && global(base) == Some("JSON")
                        && global(&json.json_receiver) == Some("JSON")
                }) && self.intact_global("JSON")
                    && json
                        .entries
                        .iter()
                        .all(|(k, v)| self.definition_key(k) && self.value(v))
            }
            E::ConstantTableLookup(lookup) => {
                let entries_ok = lookup
                    .entries
                    .iter()
                    .all(|(k, v)| self.definition_key(k) && self.value(v));
                if !entries_ok {
                    return false;
                }
                match &lookup.kind {
                    ConstantTableLookupKindIr::HasOwn {
                        callee,
                        object_receiver,
                    } => {
                        member(callee).is_some_and(|(base, key)| {
                            key == "hasOwn"
                                && global(base) == Some("Object")
                                && global(object_receiver) == Some("Object")
                        }) && self.intact_global("Object")
                            && !matches!(
                                &lookup.key.expr,
                                ExprIr::String(s) if matches!(s.as_str(), "caller" | "arguments")
                            )
                            && self.value(&lookup.key)
                    }
                    ConstantTableLookupKindIr::Get => match &lookup.key.expr {
                        ExprIr::String(name) => self.data_key(name),
                        ExprIr::Identifier(key_name)
                            if self
                                .guarded_table_keys
                                .iter()
                                .any(|(t, k)| t == &lookup.table_binding && k == key_name) =>
                        {
                            self.unwritten_guarded_keys.insert(key_name.clone());
                            self.value(&lookup.key)
                        }
                        ExprIr::Identifier(key_name) => {
                            self.require(key_name, Origin::Numeric) && self.value(&lookup.key)
                        }
                        ExprIr::Number(_)
                        | ExprIr::UnaryPlus { .. }
                        | ExprIr::UnaryMinusNumeric { .. } => self.value(&lookup.key),
                        _ => false,
                    },
                }
            }
            E::ForeignCall(..)
            | E::BigInt(..)
            | E::WellKnownSymbol(..)
            | E::Symbol { .. }
            | E::RegExpLiteral { .. }
            | E::ClassFieldNamedFunctionValue { .. }
            | E::DynamicImport { .. }
            | E::ImportMeta { .. }
            | E::ModuleNamespace { .. }
            | E::ModuleExecutionGraph(..)
            | E::ModuleEntryEvaluation(..)
            | E::ModuleBindingRead(..)
            | E::JsonModuleValue(..)
            | E::BytesModuleValue(..)
            | E::ModuleEvaluate(..)
            | E::DeferredModuleEvaluate(..)
            | E::ModuleHasAsyncDependencies(..)
            | E::ModuleDeferredImportEvaluate(..)
            | E::ModuleNamespacePublish { .. }
            | E::This
            | E::ExecutionGlobalObject
            | E::ObjectPropertyDefinition(..)
            | E::ObjectDestructuringOperation(..)
            | E::ArrayAccumulation(..)
            | E::EnvironmentIdentifier(..)
            | E::GlobalPropertyWrite { .. }
            | E::OptionalPropertyChain { .. }
            | E::DeleteOptionalPropertyChain(..)
            | E::PropertyWrite { .. }
            | E::OrdinaryPropertyLogicalAssignment(..)
            | E::OrdinaryPropertyGetCapture(..)
            | E::CapturedOrdinaryPropertyWrite(..)
            | E::OrdinaryPropertyNumericUpdate(..)
            | E::OrdinaryPropertyEagerCompoundAssignment(..)
            | E::CompoundAssignIdentifier { .. }
            | E::UnaryBitwiseNumeric { .. }
            | E::DeleteValue { .. }
            | E::DeleteIdentifier { .. }
            | E::DeleteGlobalProperty { .. }
            | E::DeleteProperty { .. }
            | E::NewTarget
            | E::TypeOfUnresolvedIdentifier { .. }
            | E::BitwiseNumeric { .. }
            | E::StringFromCharCode { .. }
            | E::TemplateObject(..)
            | E::LooseEquality { .. }
            | E::ArrayDestructure { .. }
            | E::ObjectDestructure { .. }
            | E::CallNamed { .. }
            | E::SpreadArgument(..)
            | E::CaptureArgumentList(..)
            | E::CaptureOptionalCallReference(..)
            | E::CapturedArgumentList(..)
            | E::AssertSameValue { .. }
            | E::RuntimeThrow { .. }
            | E::ClassDefinition(..)
            | E::CallMethod { .. }
            | E::SuperConstruct { .. }
            | E::SuperNewTarget
            | E::SuperConstructor
            | E::PreparedSuperConstruct(..)
            | E::SuperPropertyRead { .. }
            | E::SuperPropertyWrite { .. }
            | E::SuperPropertyMutation(..)
            | E::PrivateRead { .. }
            | E::PrivateWrite { .. }
            | E::PrivateIn { .. }
            | E::InstanceOf { .. }
            | E::In { .. }
            | E::CallIndirect { .. }
            | E::SpecOperation { .. } => false,
        }
    }
}
