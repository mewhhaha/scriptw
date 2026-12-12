//! A small counted loop over one proven numeric function. The checked
//! expressions retain their runtime dependencies on both clock and counter.
use super::*;
use crate::{Function, Instruction};
use scriptw_ir::{
    EnvironmentCompoundOperationIr, EnvironmentIdentifierIr, EnvironmentIdentifierOperationIr,
    EnvironmentIdentifierResolutionStart, ForInitIr, NumericUpdateOp, RelationalBinaryOp,
};
use wasm_encoder::BlockType;

mod integer;
use integer::{Inputs, Integer};

const CLOCK: u32 = 0;
const COUNT: u32 = 1;
const SCRATCH: u32 = 2;
const INDEX: u32 = 5;
const TOTAL: u32 = 6;

pub(in crate::emit) struct Fold {
    start: i64,
    end: i64,
    initial: i64,
    argument: Integer,
    weight: Integer,
    sum: PrefixSum,
    prints: Vec<u32>,
}

impl Fold {
    pub(super) fn admit(script: &ScriptIr, callee: &str) -> Option<ClockPrint> {
        let globals = &script.global_bindings;
        let GlobalPropertyInitializerIr::SourceFunction(id) = &globals.get(callee)?.initializer
        else {
            return None;
        };
        let function = script.functions.iter().find(|f| f.id == *id)?;
        let statements = &script.body.statements;
        let (before, rest) = statements.split_at(
            statements
                .iter()
                .position(|s| matches!(s, StatementIr::For { .. }))?,
        );
        let (clock, total, initial, modulus) = initializers(globals, before)?;
        let [StatementIr::For {
            init: Some(ForInitIr::Var(vars)),
            test: Some(test),
            update: Some(update),
            body,
            lexical_environment: None,
        }, after @ ..] = rest
        else {
            return None;
        };
        let [counter] = vars.as_slice() else {
            return None;
        };
        let index = counter.name.as_str();
        let start = literal(counter.init.as_ref()?)?;
        let (op, lhs, rhs) = match &test.expr {
            ExprIr::CompareNumber { op, lhs, rhs } | ExprIr::CompareValue { op, lhs, rhs } => {
                (op, lhs, rhs)
            }
            _ => return None,
        };
        let end = literal(rhs)?;
        let step = global_update(update)?;
        if *op != RelationalBinaryOp::LessThan
            || global_read_name(lhs)? != index
            || !(1..=256).contains(&(end - start))
            || globals.get(index)?.declarations != GlobalDeclarationSetIr::Var
            || index == clock
            || index == total
            || step.name != index
            || !matches!(
                step.operation,
                EnvironmentIdentifierOperationIr::Update {
                    operation: NumericUpdateOp::Increment,
                    ..
                }
            )
        {
            return None;
        }
        let body = match body.as_ref() {
            StatementIr::Block(block) if block.lexical_environment.is_none() => {
                let [only] = block.statements.as_slice() else {
                    return None;
                };
                only
            }
            other => other,
        };
        let StatementIr::Expression(expr) = body else {
            return None;
        };
        let assign = global_update(expr)?;
        let EnvironmentIdentifierOperationIr::EagerCompound {
            operation: EnvironmentCompoundOperationIr::Add,
            rhs,
        } = &assign.operation
        else {
            return None;
        };
        if assign.name != total {
            return None;
        }

        let inputs = Inputs {
            clock,
            radius: modulus - 1,
            index,
            start,
            end,
        };
        let (weight, call) = match &rhs.expr {
            ExprIr::BinaryNumber {
                op: ArithmeticBinaryOp::Mul,
                lhs,
                rhs,
            }
            | ExprIr::CoerciveBinaryNumber {
                op: ArithmeticBinaryOp::Mul,
                lhs,
                rhs,
            } => {
                if unary_call(lhs).is_some() {
                    (inputs.parse(rhs, 0)?, lhs.as_ref())
                } else {
                    (inputs.parse(lhs, 0)?, rhs.as_ref())
                }
            }
            _ => (Integer::constant(1), rhs.as_ref()),
        };
        let (name, value) = unary_call(call)?;
        let convert = globals.get(name)?.initializer
            == GlobalPropertyInitializerIr::BuiltinFunction(StandardBuiltinId::NumberConstructor);
        let (name, value) = if convert {
            unary_call(value)?
        } else {
            (name, value)
        };
        if name != callee {
            return None;
        }
        let argument = inputs.parse(value, 0)?;
        if argument.min < 1 || argument.max > 1_000_000 {
            return None;
        }
        let (sum, string) = PrefixSum::call(
            function,
            globals,
            &script.functions,
            argument.min as u32..=argument.max as u32,
        )?;
        // A decimal spelling of a safe integer round-trips through Number.
        // Without that conversion += could be string concatenation.
        if string && !convert {
            return None;
        }
        let product =
            i128::from(weight.min.abs().max(weight.max.abs())) * i128::from(sum.magnitude());
        if i128::from(initial.abs()) + i128::from(end - start) * product > i128::from(MAX_SAFE) {
            return None;
        }
        // At least one print makes the Script completion undefined, so the
        // value of the loop's final assignment is not externally visible.
        if after.is_empty() {
            return None;
        }
        let mut prints = Vec::new();
        for statement in after {
            let StatementIr::Expression(expr) = statement else {
                return None;
            };
            let (name, value) = unary_call(expr)?;
            if name != HostBuiltinId::Print.as_str() {
                return None;
            }
            prints.push(match global_read_name(value)? {
                key if key == clock => CLOCK,
                key if key == total => TOTAL,
                _ => return None,
            });
        }
        let fold = Self {
            start,
            end,
            initial,
            argument,
            weight,
            sum,
            prints,
        };
        Some(ClockPrint {
            modulus,
            offsets: vec![],
            body: ClockBody::Fold(fold),
        })
    }

    pub(in crate::emit) fn emit(&self, f: &mut Function, print: super::super::IntegerOutput) {
        use crate::emit::runtime_requirement::decimal::emit_integer;
        use Instruction::*;
        f.instruction(&I64Const(self.start))
            .instruction(&LocalSet(INDEX))
            .instruction(&I64Const(self.initial))
            .instruction(&LocalSet(TOTAL))
            .instruction(&Loop(BlockType::Empty));
        self.argument.emit(f);
        f.instruction(&LocalSet(COUNT));
        self.sum.emit(f, COUNT, SCRATCH);
        self.weight.emit(f);
        f.instruction(&I64Mul)
            .instruction(&LocalGet(TOTAL))
            .instruction(&I64Add)
            .instruction(&LocalSet(TOTAL))
            .instruction(&LocalGet(INDEX))
            .instruction(&I64Const(1))
            .instruction(&I64Add)
            .instruction(&LocalTee(INDEX))
            .instruction(&I64Const(self.end))
            .instruction(&I64LtS)
            .instruction(&BrIf(0))
            .instruction(&End);
        for &local in &self.prints {
            f.instruction(&LocalGet(local));
            emit_integer(f, print);
        }
    }
}

fn global_update(expr: &TypedExpr) -> Option<&EnvironmentIdentifierIr> {
    let ExprIr::EnvironmentIdentifier(reference) = &expr.expr else {
        return None;
    };
    (reference.resolution_start() == EnvironmentIdentifierResolutionStart::GlobalEnvironment)
        .then_some(reference.as_ref())
}

// Only the clock sample and a literal accumulator are initialized before the
// loop. Each declaration owns a different, non-configurable global data slot.
fn initializers<'a>(
    globals: &GlobalBindingPlan,
    statements: &'a [StatementIr],
) -> Option<(&'a str, &'a str, i64, i64)> {
    let mut prefix = Prefix {
        globals,
        sampled: false,
        modulus: None,
        bindings: BTreeMap::new(),
    };
    let mut clock = None;
    let mut accumulator = None;
    for statement in statements {
        let StatementIr::Var(vars) = statement else {
            return None;
        };
        for var in vars {
            let name = var.name.as_str();
            if globals.get(name)?.declarations != GlobalDeclarationSetIr::Var {
                return None;
            }
            let init = var.init.as_ref()?;
            if let Some(value) = literal(init) {
                if accumulator.replace((name, value)).is_some() {
                    return None;
                }
            } else if clock.replace(name).is_some()
                || !matches!(prefix.value(init, 0)?, Input::Shifted(0))
            {
                return None;
            }
        }
    }
    let (total, initial) = accumulator?;
    let clock = clock?;
    (clock != total).then_some((clock, total, initial, prefix.modulus?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};

    const SOURCE: &str = "
        function sum(n){var s=0;for(var i=0;i<n;i++)s+=i;return String(s);}
        var stamp=Date.now()%5, answer=3;
        for(var p=2;p<11;p++){answer+=(p-1)*Number(sum(11+(p+stamp)%7));}
        print(stamp); print(answer);
    ";

    fn admitted(source: &str) -> bool {
        let program = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
        matches!(
            ClockPrint::admit(program.script.as_ref().expect(source)),
            Some(ClockPrint {
                body: ClockBody::Fold(_),
                ..
            })
        )
    }

    #[test]
    fn clock_print_checks_fold_counts_and_accumulation_before_emission() {
        assert!(admitted(SOURCE));
        assert!(admitted(
            &SOURCE
                .replace("String(s)", "s")
                .replace("(p-1)*Number(sum(11+(p+stamp)%7))", "sum(10+stamp)")
        ));
        for (old, new) in [
            ("p<11", "p<259"),
            ("p++", "stamp++"),
            ("answer+=", "stamp+="),
            ("11+(p+stamp)%7", "2+(p+stamp)%7"), // p=2, stamp=-4
            ("11+(p+stamp)%7", "999999+p"),
            ("(p-1)", "(p+9007199254740991)"),
            ("answer=3", "answer=9007199254740990"),
            ("Number(sum(11+(p+stamp)%7))", "sum(11+stamp)"),
            ("return String(s)", "stamp++;return String(s)"),
            ("print(answer)", "print(answer++)"),
        ] {
            let source = SOURCE.replace(old, new);
            assert!(!admitted(&source), "{source}");
        }
    }
}
