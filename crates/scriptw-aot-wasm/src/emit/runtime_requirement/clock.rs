//! A single clock observation can feed both printed integers and a bounded
//! reduction. Fresh global data bindings are private to the script. Neither
//! the single invocation nor the bounded fold can call unproven user code.
use super::{fresh_script, global_read_name, unary_call};
use crate::control_flow::PrefixSum;
use scriptw_ir::{
    ArithmeticBinaryOp, ExprIr, GlobalBindingPlan, GlobalDeclarationSetIr,
    GlobalPropertyInitializerIr, HostBuiltinId, PropertyKeyIr, ScriptIr, SpecOperationIr,
    StandardBuiltinId, StatementIr, TypedExpr,
};
use std::collections::BTreeMap;

mod fold;
use fold::Fold;

pub(in crate::emit) enum ClockBody {
    Single { bound_offset: i64, sum: PrefixSum },
    Fold(Fold),
}

pub(crate) struct ClockPrint {
    pub(in crate::emit) modulus: i64,
    pub(in crate::emit) offsets: Vec<i64>,
    pub(in crate::emit) body: ClockBody,
}

impl ClockPrint {
    pub(crate) fn admit(script: &ScriptIr) -> Option<Self> {
        let print = HostBuiltinId::Print.as_str();
        let globals = &script.global_bindings;
        // Lowering retains declaration plans and may reserve a capture
        // slot for a global read even in a fresh script. Only the private
        // var slots verified below may occur in that environment.
        if !fresh_script(script)
            || !script
                .runtime_declarations
                .lexical_names_in_source_order
                .is_empty()
            || !script.runtime_declarations.annex_b_candidates.is_empty()
            || script.owned_env_bindings.iter().any(|slot| {
                !globals
                    .get(&slot.name)
                    .is_some_and(|binding| binding.declarations == GlobalDeclarationSetIr::Var)
            })
            || script.body.lexical_environment.is_some()
            || script.host_builtins.as_slice() != [HostBuiltinId::Print]
            || globals.get(print)?.initializer
                != GlobalPropertyInitializerIr::HostFunction(HostBuiltinId::Print)
            || globals.iter().any(|binding| match binding.declarations {
                GlobalDeclarationSetIr::None => false,
                GlobalDeclarationSetIr::Var => {
                    binding.initializer != GlobalPropertyInitializerIr::FreshUndefined
                }
                GlobalDeclarationSetIr::Function => !matches!(
                    binding.initializer,
                    GlobalPropertyInitializerIr::SourceFunction(_)
                ),
                GlobalDeclarationSetIr::FunctionAndVar => true,
            })
        {
            return None;
        }
        let mut declarations = globals
            .iter()
            .filter(|b| b.declarations == GlobalDeclarationSetIr::Function);
        if let Some(callee) = declarations.next() {
            if declarations.next().is_some() {
                return None;
            }
            return Fold::admit(script, &callee.name);
        }
        let (StatementIr::Expression(call), statements) = script.body.statements.split_last()?
        else {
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
        let ExprIr::FunctionValue(id) = &callee.expr else {
            return None;
        };
        if !args.is_empty() {
            return None;
        }
        let function = script.functions.iter().find(|f| f.id == *id)?;
        let StatementIr::Expression(last) = function.body.statements.last()? else {
            return None;
        };
        let (name, mut argument) = unary_call(last)?;
        if name != print {
            return None;
        }
        if let Some((name, inner)) = unary_call(argument) {
            if globals.get(name)?.initializer
                != GlobalPropertyInitializerIr::BuiltinFunction(
                    StandardBuiltinId::StringConstructor,
                )
            {
                return None;
            }
            argument = inner;
        }

        let mut prefix = Prefix {
            globals,
            sampled: false,
            modulus: None,
            bindings: BTreeMap::new(),
        };
        let mut offsets = Vec::new();
        for statement in statements {
            match statement {
                StatementIr::Empty => {}
                StatementIr::Var(vars) => {
                    for var in vars {
                        // Each candidate below may require a walk of the loop body.
                        if prefix.bindings.len() == 16
                            || globals.get(&var.name)?.declarations != GlobalDeclarationSetIr::Var
                        {
                            return None;
                        }
                        let value = prefix.value(var.init.as_ref()?, 0)?;
                        if prefix.bindings.insert(&var.name, value).is_some() {
                            return None;
                        }
                    }
                }
                StatementIr::Expression(expr) => {
                    let (name, arg) = unary_call(expr)?;
                    if name != print {
                        return None;
                    }
                    let Input::Shifted(offset) = prefix.value(arg, 0)? else {
                        return None;
                    };
                    offsets.push(offset);
                }
                _ => return None,
            }
        }

        // An unreduced Date.now() spans both signs and cannot fit the trip
        // range. JS remainder retains the dividend's sign, including -0.
        let modulus = prefix.modulus?;
        let radius = modulus - 1;
        for (bound, value) in prefix.bindings {
            let Input::Shifted(bound_offset) = value else {
                continue;
            };
            let max = bound_offset + radius;
            if bound_offset - radius < 1 || max > 1_000_000 {
                continue;
            }
            if let Some(sum) = PrefixSum::admit(
                function,
                globals,
                &script.functions,
                bound,
                (bound_offset - radius) as u32..=max as u32,
                argument,
            ) {
                return Some(Self {
                    modulus,
                    offsets,
                    body: ClockBody::Single { bound_offset, sum },
                });
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
enum Input {
    Millis,
    // Date.now() % modulus + offset
    Shifted(i64),
}

struct Prefix<'a> {
    globals: &'a GlobalBindingPlan,
    sampled: bool,
    modulus: Option<i64>,
    bindings: BTreeMap<&'a str, Input>,
}

const MAX_SAFE: i64 = (1_i64 << 53) - 1;

impl Prefix<'_> {
    fn value(&mut self, expr: &TypedExpr, depth: usize) -> Option<Input> {
        if depth >= 32 {
            return None;
        }
        if let Some(name) = global_read_name(expr) {
            return self.bindings.get(name).copied();
        }
        let (op, lhs, rhs) = match &expr.expr {
            ExprIr::MaterializeBinding { name, value, body } => {
                if self.sampled
                    || self.globals.get(global_read_name(value)?)?.initializer
                        != GlobalPropertyInitializerIr::BuiltinFunction(
                            StandardBuiltinId::DateConstructor,
                        )
                    || !calls_now(body, name)
                {
                    return None;
                }
                self.sampled = true;
                return Some(Input::Millis);
            }
            ExprIr::BinaryNumber { op, lhs, rhs }
            | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => (*op, lhs, rhs),
            ExprIr::CoerciveAdd { lhs, rhs } => (ArithmeticBinaryOp::Add, lhs, rhs),
            _ => return None,
        };
        let (input, delta) = match op {
            ArithmeticBinaryOp::Mod => {
                let modulus = literal(rhs)?;
                if modulus < 1
                    || !matches!(self.value(lhs, depth + 1)?, Input::Millis)
                    || *self.modulus.get_or_insert(modulus) != modulus
                {
                    return None;
                }
                return Some(Input::Shifted(0));
            }
            ArithmeticBinaryOp::Add => match literal(rhs) {
                Some(delta) => (lhs, delta),
                None => (rhs, literal(lhs)?),
            },
            ArithmeticBinaryOp::Sub => (lhs, -literal(rhs)?),
            _ => return None,
        };
        let Input::Shifted(offset) = self.value(input, depth + 1)? else {
            return None;
        };
        let offset = offset + delta;
        // Check every intermediate, even when later shifts would cancel.
        (offset.abs() + (self.modulus? - 1) <= MAX_SAFE).then_some(Input::Shifted(offset))
    }
}

fn literal(expr: &TypedExpr) -> Option<i64> {
    let (value, sign) = match &expr.expr {
        ExprIr::UnaryMinusNumeric { expr } => (&expr.expr, -1),
        value => (value, 1),
    };
    let ExprIr::Number(bits) = value else {
        return None;
    };
    let value = f64::from_bits(*bits);
    (value.fract() == 0.0 && value.abs() <= MAX_SAFE as f64).then(|| sign * value as i64)
}

fn calls_now(body: &TypedExpr, receiver: &str) -> bool {
    let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(this),
        args,
        static_regexp_compilation: None,
    } = &body.expr
    else {
        return false;
    };
    let target = match &callee.expr {
        ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::StaticString(key),
        } if key == "now" => target.as_ref(),
        ExprIr::SpecOperation {
            operation: SpecOperationIr::GetV,
            operands,
        } => {
            let [target, key] = operands.as_slice() else {
                return false;
            };
            if !matches!(&key.expr, ExprIr::String(key) if key == "now") {
                return false;
            }
            target
        }
        _ => return false,
    };
    args.is_empty()
        && matches!(&target.expr, ExprIr::Identifier(name) if name == receiver)
        && matches!(&this.expr, ExprIr::Identifier(name) if name == receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};

    fn plan(prefix: &str, output: &str) -> Option<ClockPrint> {
        let source = format!(
            "{prefix} (function(){{var total=0; for(var k=0;k<count;k++)total+=k; print({output});}})();"
        );
        let program = scriptw_ir::lower(&parse(&source, ParseOptions::script()).unwrap());
        ClockPrint::admit(program.script.as_ref().expect(&source))
    }

    #[test]
    fn scalar_output_needs_neither_gc_nor_linear_memory() {
        use wasmparser::{Parser, Payload, Validator, WasmFeatures};

        let source = "var count=Date.now()%4+4; (function(){var total=0; for(var k=0;k<count;k++)total+=k; print(total);})();";
        let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
        let artifact = crate::emit(&program).unwrap();
        assert!(artifact.runtime().is_none());
        Validator::new_with_features(WasmFeatures::default() - WasmFeatures::GC)
            .validate_all(&artifact.bytes)
            .unwrap();
        for section in Parser::new(0).parse_all(&artifact.bytes) {
            assert!(!matches!(section.unwrap(), Payload::MemorySection(_)));
        }
    }

    #[test]
    fn clock_print_shares_one_sample_and_selects_the_actual_bound() {
        let print = plan(
            "var t=Date.now(), seed=t%7, alternate=seed+50, count=11+seed;
             print(alternate); print(seed-2); print(count);",
            "String(total)",
        )
        .expect("exact shifts of the same sample");
        assert_eq!(print.modulus, 7);
        assert_eq!(print.offsets, [50, -2, 11]);
        assert!(matches!(
            print.body,
            ClockBody::Single {
                bound_offset: 11,
                ..
            }
        ));

        let print = plan("var count=Date.now()%4+4;", "total").unwrap();
        assert!(matches!(
            print.body,
            ClockBody::Single {
                bound_offset: 4,
                ..
            }
        ));
        assert!(print.offsets.is_empty());
    }

    #[test]
    fn clock_print_declines_effects_and_unsafe_signed_ranges() {
        for prefix in [
            "var count=Date.now()%4+3;", // -3 produces zero trips
            "var count=Date.now()%4+999998;",
            "var count=Date.now()%0+4;",
            "var count=Date.now()%2.5+4;",
            "var count=Date.now()+8;",
            "var seed=Date.now()%4, bad=seed+9007199254740991, count=bad-9007199254740983;",
            "var count=Date.now()%4+4; print(Date.now()%4);",
            "var count=Date.now()%4+4; count++;",
            "var count=Date.now(print(1))%4+4;",
            "var count=Date.now()%4+{valueOf(){print(1);return 4;}};",
            "Date.now=()=>3; var count=Date.now()%4+4;",
            "var count=Date.now()%4+4; print(count, count);",
        ] {
            assert!(plan(prefix, "total").is_none(), "{prefix}");
        }
        assert!(plan("var count=Date.now()%4+4;", "total++").is_none());
    }

    #[test]
    fn clock_print_requires_stable_indices_and_order_for_every_count() {
        let eligible = |body: &str| {
            let source = format!("var n=4+Date.now()%4; (function(){{var a=[]; {body}}})();");
            let program = scriptw_ir::lower(&parse(&source, ParseOptions::script()).unwrap());
            ClockPrint::admit(program.script.as_ref().unwrap()).is_some()
        };
        let sorted = "for(var i=n;i>0;i--)a.push(3*i+5);
            var b=a.toSorted(function(x,y){return x-y;});
            var s=a[0];for(var j=0;j<b.length;j++)s+=(j+1)*b[j];print(s);";
        assert!(eligible(sorted));
        for (from, to) in [
            ("3*i+5", "20-i"),
            ("return x-y", "a[0]=1;return x-y"),
            ("*b[j]", "*a[j]"),
            ("s=a[0]", "s=a[1]"),
            ("j=0", "j=b.length-7"),
        ] {
            assert!(!eligible(&sorted.replace(from, to)), "{to}");
        }
        let joined = "for(var i=0;i<n;i++)a.push('xy');var s=a.join(',');
            print(s.length+s.charCodeAt(1)+s.charCodeAt(s.length-2));";
        assert!(eligible(joined));
        for (from, to) in [
            ("At(1)", "At(2)"),
            ("length-2", "length-3"),
            ("'xy'", "i%2===0?'xy':'z'"),
            ("a.join(',')", "a.join(print(1))"),
        ] {
            assert!(!eligible(&joined.replace(from, to)), "{to}");
        }
    }
}
