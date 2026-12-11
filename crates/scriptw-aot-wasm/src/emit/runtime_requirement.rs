use super::{
    write_size_report_file_if_requested, CompletionKind, EmitError, EmittedFunction, Function,
    FunctionBodyBudget, Instruction, LocalDeclarations, ModuleCode, RuntimeModuleTypes,
    StaticSignature, WasmArtifact, WasmRuntimeValueTag,
};
use crate::control_flow::ClosedNumbers;
use crate::data::StringPool;
use scriptw_ir::{
    ArithmeticBinaryOp, BlockIr, ExprIr, GlobalBindingPlan, GlobalDeclarationSetIr,
    GlobalPropertyInitializerIr, HostBuiltinId, ScriptIr, StatementIr, TypedExpr, ValueKind,
};
use std::collections::BTreeSet;

/// Elide Realm bootstrap only when the lowered script cannot observe it.
/// This is a conservative IR proof: every unrecognized operation retains the
/// ordinary runtime, including declarations, observable coercions, calls and
/// abrupt exits. Admitted expressions use the standard Wasm expression emitter.
#[derive(Debug)]
pub(crate) struct StandaloneAdmission<'script> {
    script: &'script ScriptIr,
    pool: StringPool,
}

impl<'script> StandaloneAdmission<'script> {
    pub(crate) fn new(script: &'script ScriptIr) -> Option<Self> {
        if !script_has_standalone_environment(script) || !script.host_builtins.is_empty() {
            return None;
        }
        let mut literals = BTreeSet::new();
        if !block_is_runtime_free(&script.body, &mut literals) {
            return None;
        }
        Some(Self {
            script,
            pool: StringPool::from_standalone_literals(literals),
        })
    }

    pub(crate) fn script(&self) -> &'script ScriptIr {
        self.script
    }

    pub(crate) fn pool(&self) -> &StringPool {
        &self.pool
    }
}

fn script_has_standalone_environment(script: &ScriptIr) -> bool {
    script.functions.is_empty() && isolated_script(script)
}

fn isolated_script(script: &ScriptIr) -> bool {
    script.eval_environment.is_none()
        && script.foreign_modules.is_empty()
        && script.module_prelude.is_none()
        && script.prepared_scripts.is_empty()
        && script.runtime_declarations == Default::default()
        && script.script_entry_after_prelude.is_none()
        && script.prepared_dynamic_functions.is_empty()
        && script.owned_env_bindings.is_empty()
        && script.global_bindings.lexical_bindings().is_empty()
        && script.top_level_this_uses == 0
}

/// A fresh script containing just an immediately invoked function. Only
/// global reads of known initial bindings are permitted inside the call.
fn closed_call(script: &ScriptIr) -> Option<(ClosedNumbers<'_>, &StatementIr)> {
    if !isolated_script(script)
        || script.body.lexical_environment.is_some()
        || script
            .global_bindings
            .iter()
            .any(|b| b.declarations != GlobalDeclarationSetIr::None)
    {
        return None;
    }
    let [StatementIr::Expression(call)] = script.body.statements.as_slice() else {
        return None;
    };
    let ExprIr::CallIndirect {
        direct_eval: None,
        this_arg: None,
        static_regexp_compilation: None,
        callee,
        args,
    } = &call.expr
    else {
        return None;
    };
    if !args.is_empty() {
        return None;
    }
    let ExprIr::FunctionValue(id) = &callee.expr else {
        return None;
    };
    let function = script.functions.iter().find(|f| f.id == *id)?;
    ClosedNumbers::prefix(function, &script.global_bindings, &script.functions)
}

fn unary_call(value: &TypedExpr) -> Option<(&str, &TypedExpr)> {
    let ExprIr::CallIndirect {
        direct_eval: None,
        this_arg: None,
        static_regexp_compilation: None,
        callee,
        args,
    } = &value.expr
    else {
        return None;
    };
    let [arg] = args.as_slice() else { return None };
    Some((global_read_name(callee)?, arg))
}

/// An isolated script with a proven scalar completion.
pub(crate) enum StandalonePrimitive {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
}

impl StandalonePrimitive {
    pub(crate) fn admit(script: &ScriptIr) -> Option<Self> {
        if !script.functions.is_empty() && script.host_builtins.is_empty() {
            let (facts, StatementIr::Return(value)) = closed_call(script)? else {
                return None;
            };
            return Some(Self::Number(facts.number(value)? as f64));
        }
        if !script_has_standalone_environment(script)
            || !script.host_builtins.is_empty()
            || script.body.lexical_environment.is_some()
            || script
                .global_bindings
                .iter()
                .any(|binding| binding.declarations != GlobalDeclarationSetIr::None)
        {
            return None;
        }
        let mut completion = Self::Undefined;
        for statement in &script.body.statements {
            match statement {
                StatementIr::Empty => {}
                StatementIr::Expression(expr) => {
                    completion = Self::expression(expr, &script.global_bindings)?;
                }
                _ => return None,
            }
        }
        Some(completion)
    }

    fn expression(expr: &TypedExpr, globals: &GlobalBindingPlan) -> Option<Self> {
        Some(match &expr.expr {
            ExprIr::Undefined => Self::Undefined,
            ExprIr::Null => Self::Null,
            ExprIr::Boolean(value) => Self::Boolean(*value),
            ExprIr::Void { expr } => {
                Self::expression(expr, globals)?;
                Self::Undefined
            }
            _ if global_read_name(expr)
                .and_then(|name| globals.get(name))
                .is_some_and(|binding| {
                    binding.initializer == GlobalPropertyInitializerIr::Undefined
                }) =>
            {
                Self::Undefined
            }
            _ => Self::Number(constant_number(expr, globals)?),
        })
    }

    pub(super) fn wire(&self) -> (crate::WasmRuntimeValueTag, i64) {
        use crate::WasmRuntimeValueTag as Tag;
        match self {
            Self::Undefined => (Tag::Undefined, 0),
            Self::Null => (Tag::Null, 0),
            Self::Boolean(value) => (Tag::Boolean, i64::from(*value)),
            Self::Number(value) => (Tag::Number, value.to_bits() as i64),
        }
    }
}

pub(super) fn emit_standalone_primitive(
    primitive: &StandalonePrimitive,
) -> Result<WasmArtifact, EmitError> {
    use wasm_encoder::{ExportKind, ExportSection, Module, TypeSection};

    let mut types = TypeSection::new();
    let signature = StaticSignature::Main.definition(&RuntimeModuleTypes::canonical_layouts());
    types.ty().function(
        signature.parameters().iter().copied(),
        signature.results().iter().copied(),
    );
    let mut main = Function::new(LocalDeclarations::from_types([]));
    let (tag, scalar) = primitive.wire();
    finish_scalar_main(&mut main, tag, scalar);
    let mut code = ModuleCode::new(0);
    code.push(EmittedFunction::main(main));
    let (functions, code, table) = code.finish();
    let mut exports = ExportSection::new();
    exports.export("main", ExportKind::Func, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&code);
    finish_standalone(module, table, tag, "data segments: 0".into())
}

pub(super) fn finish_scalar_main(main: &mut Function, tag: WasmRuntimeValueTag, scalar: i64) {
    main.instruction(&Instruction::I32Const(tag.tag()));
    main.instruction(&Instruction::I64Const(scalar));
    main.instruction(&Instruction::RefNull(
        wasm_encoder::RefType::EQREF.heap_type,
    ));
    main.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
    main.instruction(&Instruction::I32Const(0));
    main.instruction(&Instruction::End);
}

pub(super) fn finish_standalone(
    mut module: wasm_encoder::Module,
    table: crate::emitted_function::ModuleFunctionTable,
    tag: WasmRuntimeValueTag,
    sections: String,
) -> Result<WasmArtifact, EmitError> {
    if let Some(budget) = FunctionBodyBudget::from_env() {
        table.check_budget(budget)?;
    }
    module.section(&table.name_section());
    let profile = crate::RuntimeSourceCompilationProfile::Portable;
    module.section(&wasm_encoder::CustomSection {
        name: crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION.into(),
        data: (&[profile.wire()][..]).into(),
    });
    let function_sizes = table.summaries();
    write_size_report_file_if_requested(&function_sizes);
    Ok(WasmArtifact {
        bytes: module.finish(),
        invariant_note: "direct-js-to-wasm module",
        debug_dump: format!(
            "module: js-aot\nexport func: main -> tag/scalar/reference/kind/target\nmain completion ABI: tag/scalar/reference/kind/target\nstatic result kind: {}\nlocals: 0\n{sections}\nruntime helper functions: 0\nemitted code bytes: {}",
            tag.value_kind().as_str(),
            table.total_body_bytes(),
        ),
        function_sizes,
        gc_host_imports: Vec::new(),
        runtime: None,
        site_map: crate::profile::SiteMap::default(),
    })
}

/// A complete script whose only observable operations are calls
/// to the initial host print binding. Each span has already passed the host's
/// signed i32 bounds check and uses the linked print encoder's UTF-8 policy.
#[derive(Debug)]
pub(crate) struct StandalonePrint {
    pub(crate) bytes: Vec<u8>,
    pub(crate) lines: Vec<(i32, i32)>,
}

impl StandalonePrint {
    pub(crate) fn admit(script: &ScriptIr) -> Option<Self> {
        if script.host_builtins.as_slice() != [HostBuiltinId::Print] || !isolated_script(script) {
            return None;
        }
        let print = HostBuiltinId::Print.as_str();
        let binding = script.global_bindings.get(print)?;
        if binding.initializer != GlobalPropertyInitializerIr::HostFunction(HostBuiltinId::Print)
            || script.body.lexical_environment.is_some()
            || script
                .global_bindings
                .iter()
                .any(|binding| binding.declarations != GlobalDeclarationSetIr::None)
        {
            return None;
        }

        if !script.functions.is_empty() {
            let (facts, StatementIr::Expression(call)) = closed_call(script)? else {
                return None;
            };
            let (name, mut argument) = unary_call(call)?;
            if name != print {
                return None;
            }
            if let Some((name, value)) = unary_call(argument) {
                if script.global_bindings.get(name)?.initializer
                    != GlobalPropertyInitializerIr::BuiltinFunction(
                        scriptw_ir::StandardBuiltinId::StringConstructor,
                    )
                {
                    return None;
                }
                argument = value;
            }
            let bytes = facts.number(argument)?.to_string().into_bytes();
            return Some(Self {
                lines: vec![(0, i32::try_from(bytes.len()).ok()?)],
                bytes,
            });
        }

        let mut bytes = Vec::new();
        let mut lines = Vec::new();
        for statement in &script.body.statements {
            let argument = match statement {
                StatementIr::Empty => continue,
                StatementIr::Expression(TypedExpr {
                    expr: ExprIr::String(_),
                    ..
                }) if lines.is_empty() => continue,
                StatementIr::Expression(TypedExpr {
                    expr:
                        ExprIr::CallIndirect {
                            direct_eval: None,
                            this_arg: None,
                            static_regexp_compilation: None,
                            callee,
                            args,
                        },
                    ..
                }) if global_read_name(callee) == Some(print) => {
                    let [argument] = args.as_slice() else {
                        return None;
                    };
                    argument
                }
                _ => return None,
            };
            let line = constant_print_text(argument, &script.global_bindings)?;
            let start = i32::try_from(bytes.len()).ok()?;
            let len = i32::try_from(line.len()).ok()?;
            start.checked_add(len)?;
            bytes.extend_from_slice(line.as_bytes());
            lines.push((start, len));
        }
        (!lines.is_empty()).then_some(Self { bytes, lines })
    }
}

fn global_read_name(expression: &TypedExpr) -> Option<&str> {
    match &expression.expr {
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } => Some(name),
        _ => None,
    }
}

fn constant_print_text(expression: &TypedExpr, globals: &GlobalBindingPlan) -> Option<String> {
    Some(match &expression.expr {
        ExprIr::String(text) => String::from_utf16_lossy(&scriptw_ir::decode_js_string_utf16(text)),
        ExprIr::Undefined => "undefined".into(),
        ExprIr::Null => "null".into(),
        ExprIr::Boolean(value) => value.to_string(),
        _ if global_read_name(expression)
            .and_then(|name| globals.get(name))
            .is_some_and(|binding| {
                binding.initializer == GlobalPropertyInitializerIr::Undefined
            }) =>
        {
            "undefined".into()
        }
        ExprIr::Void { expr } if expression_is_runtime_free(expr, &mut BTreeSet::new()) => {
            "undefined".into()
        }
        _ => {
            let number = constant_number(expression, globals)?;
            if number.is_nan() {
                "NaN".into()
            } else if number == f64::INFINITY {
                "Infinity".into()
            } else if number == f64::NEG_INFINITY {
                "-Infinity".into()
            } else if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
                // Every safe integer has its exact decimal spelling here.
                // The conversion also gives both signed zeros the spelling 0.
                (number as i64).to_string()
            } else {
                return None;
            }
        }
    })
}

fn constant_number(expression: &TypedExpr, globals: &GlobalBindingPlan) -> Option<f64> {
    if expression.kind != ValueKind::Number {
        return None;
    }
    Some(match &expression.expr {
        ExprIr::Number(bits) => f64::from_bits(*bits),
        ExprIr::UnaryPlus { expr } => constant_number(expr, globals)?,
        ExprIr::UnaryMinusNumeric { expr } => -constant_number(expr, globals)?,
        ExprIr::BinaryNumber { op, lhs, rhs } | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
            let lhs = constant_number(lhs, globals)?;
            let rhs = constant_number(rhs, globals)?;
            match op {
                ArithmeticBinaryOp::Add => lhs + rhs,
                ArithmeticBinaryOp::Sub => lhs - rhs,
                ArithmeticBinaryOp::Mul => lhs * rhs,
                ArithmeticBinaryOp::Div => lhs / rhs,
                ArithmeticBinaryOp::Mod => lhs % rhs,
                ArithmeticBinaryOp::Exp => return None,
            }
        }
        _ => match globals.get(global_read_name(expression)?)?.initializer {
            GlobalPropertyInitializerIr::NaN => f64::NAN,
            GlobalPropertyInitializerIr::Infinity => f64::INFINITY,
            _ => return None,
        },
    })
}

fn block_is_runtime_free<'s>(block: &'s BlockIr, literals: &mut BTreeSet<&'s str>) -> bool {
    block.lexical_environment.is_none()
        && block
            .statements
            .iter()
            .all(|statement| statement_is_runtime_free(statement, literals))
}

fn statement_is_runtime_free<'s>(
    statement: &'s StatementIr,
    literals: &mut BTreeSet<&'s str>,
) -> bool {
    match statement {
        StatementIr::Empty => true,
        StatementIr::Expression(expression) => expression_is_runtime_free(expression, literals),
        StatementIr::Block(block) => block_is_runtime_free(block, literals),
        StatementIr::LexicalBlock(statements) => statements
            .iter()
            .all(|statement| statement_is_runtime_free(statement, literals)),
        _ => false,
    }
}

fn expression_is_runtime_free<'s>(
    expression: &'s TypedExpr,
    literals: &mut BTreeSet<&'s str>,
) -> bool {
    match &expression.expr {
        ExprIr::Undefined | ExprIr::Null | ExprIr::Boolean(_) | ExprIr::Number(_) => true,
        ExprIr::String(value) => {
            literals.insert(value.as_str());
            true
        }
        ExprIr::Void { expr } | ExprIr::DeleteValue { expr } | ExprIr::LogicalNot { expr } => {
            expression_is_runtime_free(expr, literals)
        }
        ExprIr::UnaryPlus { expr }
        | ExprIr::UnaryMinusNumeric { expr }
        | ExprIr::UnaryBitwiseNumeric { expr, .. } => number_is_runtime_free(expr, literals),
        ExprIr::BinaryNumber { op, lhs, rhs } | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
            // Exponentiation calls a separately planned host function. All
            // remaining Number operations emit scalar Wasm instructions.
            let scalar_operation = match op {
                ArithmeticBinaryOp::Add
                | ArithmeticBinaryOp::Sub
                | ArithmeticBinaryOp::Mul
                | ArithmeticBinaryOp::Div
                | ArithmeticBinaryOp::Mod => true,
                ArithmeticBinaryOp::Exp => false,
            };
            scalar_operation
                && expression.kind == ValueKind::Number
                && number_is_runtime_free(lhs, literals)
                && number_is_runtime_free(rhs, literals)
        }
        ExprIr::CompareNumber { lhs, rhs, .. } => {
            number_is_runtime_free(lhs, literals) && number_is_runtime_free(rhs, literals)
        }
        ExprIr::Comma { lhs, rhs } | ExprIr::LogicalShortCircuit { lhs, rhs, .. } => {
            expression_is_runtime_free(lhs, literals) && expression_is_runtime_free(rhs, literals)
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            expression_is_runtime_free(condition, literals)
                && expression_is_runtime_free(then_expr, literals)
                && expression_is_runtime_free(else_expr, literals)
        }
        _ => false,
    }
}

fn number_is_runtime_free<'s>(expression: &'s TypedExpr, literals: &mut BTreeSet<&'s str>) -> bool {
    expression.kind == ValueKind::Number && expression_is_runtime_free(expression, literals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{DataKind, Parser, Payload, TypeRef, Validator, WasmFeatures};

    #[test]
    fn private_sequence_projections_need_no_runtime() {
        for (source, expected) in [
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-1024.js"), "60415"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-4096.js"), "75775"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-mixed-1024.js"), "1791"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/dynamic-string-4096.js"), "32768"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/folded-string-4096.js"), "24576"),
            ("(function(){var a=[];for(var k=8;k>1;k--)a.push(k%3===0?null:'X');var t=a.join('-');print(t.length+t.charCodeAt(1))})();","56"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/objects.js"), "149600"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/retained-objects.js"), "134250496"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/sort-reverse-128.js"), "707264"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/sort-sorted-512.js"), "44870400"),
            (include_str!("../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/to-sorted-512.js"), "44870912"),
            ("(function(){var a=[];for(var k=3;k<8;k++)a.push({value:k*2});var s=7;for(var j=0;j<a.length;j++)s+=a[j].value;print(s)})();","57"),
            ("(function(){var a=[];for(var k=0;k<1000000000;k++)a.push({v:k%7});var s=0;for(var j=0;j<a.length;j++)s+=a[j].v;print(s)})();","2999999997"),
        ] {
            let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
            let print = StandalonePrint::admit(program.script.as_ref().unwrap()).expect(source);
            assert_eq!(print.bytes, expected.as_bytes(),"{source}");
            assert!(crate::emit(&program).unwrap().runtime().is_none());
        }
    }

    #[test]
    fn private_sequence_declines_escapes_effects_and_unproven_bounds() {
        for body in [
            "for(var i=0;i<3;i++)a.push('x');var t=a.join('');var s=t.charCodeAt(3);",
            "for(var i=0;i<3;i++)a.push('x');var s=a.join({toString(){return 'y'}}).length;",
            "for(var i=0;i<3;i++)a.push(i%2===1?print(2):'x');var s=a.join('').length;",
            "for(var i=0;i<1000000000;i++)a.push('long');var s=a.join('').length;",
            "var t='x';for(var i=0;i<3;i++){t=i%2?'x':'xx';s+=t.length;}",
            "var t='x';for(var i=0;i<3;i++){t=print(i)?'y':'x';s+=t.length;}",
            "var b=a; for(var i=0;i<3;i++)a.push(i);",
            "for(var i=0;i<3;i++)a.push({x:i,unused:print(i)});",
            "for(var i=0;i<3;i++)a.push({get x(){return i;}});",
            "for(var i=0;i<3;i++)a.push({x:a.length});",
            "for(var i=0;i<3;i++)a.push(i); a[1]=0;",
            "for(var i=0;i<3;i++)a.push(i); a.sort((x,y)=>y-x);",
            "for(var i=0;i<3;i++)a.push(i); a.sort((x,y)=>{print(x);return x-y});",
            "for(var i=0;i<3;i++)a.push(i); for(var i=0;i<=a.length;i++)s+=a[i];",
            "for(var i=0;i<3;i++)a.push({x:i}); for(var i=0;i<3;i++)s+=a[i].missing;",
            "for(var i=0;i<3;i++)a.push(i); for(var i=0;i<3;i++)s+=a[i]+s;",
            "for(var i=0;i<3;i++)a.push([i]); for(var c=0;c<2;c++)for(var i=0;i<3;i++)s+=a[i][c];",
            "for(var i=0;i<3;i++)a.push(i+9007199254740991);",
            "var b=[];for(var j=0;j<2;j++)b.push(j);for(var i=0;i<3;i++)a.push([i,i]);for(var c=0;c<b.length;c++)for(var b=0;b<3;b++)s+=a[b][c];",
        ] {
            let source = format!("(function(){{var a=[],s=0;{body}print(s)}})()");
            let program = scriptw_ir::lower(&parse(&source, ParseOptions::script()).unwrap());
            assert!(
                StandalonePrint::admit(program.script.as_ref().unwrap()).is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn closed_number_results_use_only_the_scalar_or_print_abi() {
        for (source, expected) in [
            ("(function(){var a=['😀','a',''],s=0; for(var i=1;i<4;i++)s+=a.join('::').length;print(s)})();", "21"),
            ("(function(){var f=Math.imul,s=2147483647;for(var i=0;i<2;i++)s=f(s,3);print(s)})();", "2147483639"),
            ("(function(){var s=1;for(var i=0;i<=2147483647;i++)s=Math.imul(s,3);print(s)})();", "1"),
            ("(function(){var s=7; for(var i=2;i<7;i++)s+=i*3+1;print(s)})();", "72"),
            ("(function(){var s=9; for(var i=0;i<3;i++){s=(Math.imul(s,3)-2)>>>0;} print(String(s))})();", "217"),
            ("(function(){var s=0; for(var i=0;i<5;i++)s+=i; for(var j=1;j<3;j++)s+=j; print(s)})();", "13"),
        ] {
            let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
            let print = StandalonePrint::admit(program.script.as_ref().unwrap()).expect(source);
            assert_eq!(print.bytes, expected.as_bytes());
            assert!(crate::emit(&program).unwrap().runtime().is_none());
        }
        let source = "(function(){var s=0; for(var i=0;i<20;i++)s+=i;return s;})();";
        let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
        assert!(matches!(
            StandalonePrimitive::admit(program.script.as_ref().unwrap()),
            Some(StandalonePrimitive::Number(190.0))
        ));
    }

    #[test]
    fn closed_number_proof_rejects_effects_unsafe_prefixes_and_aliases() {
        for source in [
            "(function(){var a=['a']; a.join=()=>''; print(a.join().length)})();",
            "(function(){var a=[{toString(){return 'x'}}]; print(a.join().length)})();",
            "(function(){var s=1;for(var i=0;i<3;i++)s+=s;print(s)})();",
            "(function(){var s=0;for(var i=0;i<3;i++)s+=i+9007199254740991;print(s)})();",
            "(function(){var s=9007199254740991;for(var i=0;i<2;i++)s+=1;print(s)})();",
            "(function(){var s=0;for(var i=0;i<3;i++)s=(Math.imul(s,3)+i)>>>0;print(s)})();",
            "(function(){var s=0;for(var i=0;i<3;i++)s+=i++;print(s)})();",
            "(function(){var s=0;for(var i=0;i<3;i++)i+=2;print(s)})();",
            "(function(x=print(1)){var s=0;print(s)})();",
            "(function*(){var s=0;print(s)})();",
            "(function(){var print=1;print(2)})();",
            "Math.imul=()=>7;(function(){var s=0;for(var i=0;i<3;i++)s=Math.imul(s,2);print(s)})();",
        ] {
            let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
            assert!(StandalonePrint::admit(program.script.as_ref().unwrap()).is_none(), "{source}");
        }
    }

    #[test]
    fn standalone_print_module_has_the_host_abi_and_exact_utf8_image() {
        let source = r#"
            "use strict";
            print("scriptw-startup-ok");
            print("\0\ud800x\udfff\u{1f600}");
            print((1 + 2) * 3);
            print(-0);
            print(0 / 0);
            print(Infinity);
            print(-1 / 0);
            print(false);
            print(null);
            print(undefined);
        "#;
        let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
        let artifact = crate::emit(&program).unwrap();
        assert!(artifact.runtime().is_none());
        Validator::new_with_features(WasmFeatures::default() | WasmFeatures::GC)
            .validate_all(&artifact.bytes)
            .unwrap();
        let mut imports = 0;
        let mut memory_export = false;
        let mut image = None;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for entry in section.into_imports() {
                        let entry = entry.unwrap();
                        assert_eq!(entry.module, crate::HOST_IMPORT_MODULE);
                        assert_eq!(entry.name, crate::HOST_IMPORT_PRINT_LINE_UTF8);
                        assert!(matches!(entry.ty, TypeRef::Func(index)
                            if index == crate::StaticSignature::HostPrint.type_index()));
                        imports += 1;
                    }
                }
                Payload::ExportSection(section) => {
                    for entry in section {
                        let entry = entry.unwrap();
                        memory_export |= entry.name == "memory"
                            && entry.kind == wasmparser::ExternalKind::Memory
                            && entry.index == 0;
                    }
                }
                Payload::DataSection(section) => {
                    assert_eq!(section.count(), 1);
                    let segment = section.into_iter().next().unwrap().unwrap();
                    assert!(matches!(
                        segment.kind,
                        DataKind::Active {
                            memory_index: 0,
                            ..
                        }
                    ));
                    image = Some(segment.data);
                }
                _ => {}
            }
        }
        assert_eq!(imports, 1);
        assert!(memory_export);
        assert_eq!(
            image.unwrap(),
            "scriptw-startup-ok\0�x�😀90NaNInfinity-Infinityfalsenullundefined".as_bytes()
        );
    }

    #[test]
    fn standalone_print_refuses_mutable_callees_and_unproved_conversions() {
        for source in [
            "var print; print('hello');",
            "delete print; print('hello');",
            "globalThis['print'] = 1; print('hello');",
            "with ({ print: 1 }) print('hello');",
            "eval(''); print('hello');",
            "globalThis.print('hello');",
            "print({});",
            "print(1.5);",
            "print(1, 2);",
            "print('hello'); 42;",
        ] {
            let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
            assert!(
                StandalonePrint::admit(program.script.as_ref().unwrap()).is_none(),
                "{source}"
            );
        }
    }
}
