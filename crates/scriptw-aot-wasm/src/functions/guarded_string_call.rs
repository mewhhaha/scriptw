//! Fixed-arity primitive String calls keep their guards and saved-operand
//! dispatch in R. P only saves the evaluated operands and consumes the result.
use super::*;
use crate::gc_types::{GcI32Constant, ProgramInstanceLocals, StringValue, ValueLocals};
use crate::runtime_helpers::{
    HelperParameters, LocalCall0Arguments, LocalCall1Arguments, LocalCall2Arguments,
    StringGuardedIndexOf1Arguments, StringGuardedIndexOf1Parameters, StringGuardedSlice1Arguments,
    StringGuardedSlice1Parameters, StringGuardedSlice2Arguments, StringGuardedSlice2Parameters,
    StringGuardedToLowerCase0Arguments, StringGuardedToLowerCase0Parameters,
    StringGuardedTrim0Arguments, StringGuardedTrim0Parameters,
};

pub(super) enum GuardedStringCall {
    IndexOf1,
    Slice1,
    Slice2,
    Trim0,
    ToLowerCase0,
}

impl GuardedStringCall {
    pub(super) fn nominate(
        arity: usize,
        matches: impl Fn(StandardBuiltinId, &str) -> bool,
    ) -> Option<Self> {
        use StandardBuiltinId::*;
        match arity {
            0 if matches(StringPrototypeTrim, "trim") => Some(Self::Trim0),
            0 if matches(StringPrototypeToLowerCase, "toLowerCase") => Some(Self::ToLowerCase0),
            1 if matches(StringPrototypeIndexOf, "indexOf") => Some(Self::IndexOf1),
            1 if matches(StringPrototypeSlice, "slice") => Some(Self::Slice1),
            2 if matches(StringPrototypeSlice, "slice") => Some(Self::Slice2),
            _ => None,
        }
    }

    pub(super) fn try_emit(
        self,
        builder: &mut FunctionBuilder<'_>,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        continuation: &CallContinuation,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        // The shared fallback is a continuing call. Proper tail calls keep
        // their ordinary transfer so custom methods can reuse the activation.
        if !matches!(continuation, CallContinuation::Continue)
            || arguments.iter().any(|arg| {
                matches!(
                    arg.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            })
        {
            return Ok(false);
        }

        let s = builder.runtime_schema();
        let mut saved = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = s.reserve_value_local(f);
            builder.compile_expr_to_value(argument, &value, f)?;
            builder.emit_propagate_current_throw_if_needed(f);
            saved.push(value);
        }

        let realm = builder.load_current_realm(f);
        let base = builder.runtime_helper_base()?;
        let result = s.reserve_completion(f);
        macro_rules! call {
            ($arguments:ident $(, $arg:ident)*) => {
                s.call_helper(
                    $arguments::new(
                        callee,
                        receiver,
                        $($arg,)*
                        &realm,
                        builder.current_environment(),
                        builder.current_program(),
                    ),
                    base,
                    f,
                )
                .store(&result, f)
            };
        }
        match (self, saved.as_slice()) {
            (Self::IndexOf1, [first]) => call!(StringGuardedIndexOf1Arguments, first),
            (Self::Slice1, [first]) => call!(StringGuardedSlice1Arguments, first),
            (Self::Slice2, [first, second]) => call!(StringGuardedSlice2Arguments, first, second),
            (Self::Trim0, []) => call!(StringGuardedTrim0Arguments),
            (Self::ToLowerCase0, []) => call!(StringGuardedToLowerCase0Arguments),
            _ => unreachable!("guarded String call has its nominated arity"),
        }
        realm.clear(f);
        builder.emit_propagate_pending_throw(&result, &[], f);
        output.copy_from(result.value(), f);
        result.clear(f);
        for value in saved.into_iter().rev() {
            value.clear(f);
        }
        Ok(true)
    }
}

/// All five signatures use the same primitive admission, actual native-code
/// and defining-Realm guard, and exact-arity fallback with the saved operands.
macro_rules! guarded_string_helper {
    ($compile:ident, $parameters:ident, $builtin:ident,
     $fallback:ident [$($arg:ident),*],
     $kernel:ident [$($kernel_arg:expr),*], $p:ident) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
                let s = self.runtime_schema();
                let mut f = self.begin_helper_body($parameters::ID);
                let $p = s.helper_parameters::<$parameters>(&mut f);
                let result = s.reserve_completion(&mut f);
                let done = self.open_frame(ControlFrameKind::Block, &mut f);
                let miss = self.open_frame(ControlFrameKind::Block, &mut f);
                $p.this_value.tag().load(&mut f);
                f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                f.instruction(&Instruction::I32Ne);
                self.emit_branch_if_to_target(miss, &mut f);
                self.emit_with_current_native_builtin(
                    &$p.callee,
                    StandardBuiltinId::$builtin,
                    &mut f,
                    |builder, f| {
                        let string = s.reserve_gc_local(f).initialize(
                            $p.this_value.cast_reference::<StringValue>(s, f),
                            f,
                        );
                        builder.$kernel(&string, $($kernel_arg,)* &result, miss, f)?;
                        string.clear(f);
                        result.target().set_constant(0, f);
                        builder.emit_branch_to_target(done, f);
                        Ok(())
                    },
                )?;
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                let program = ProgramInstanceLocals::bind(
                    s,
                    $p.caller_program.load(s, &mut f),
                    &mut f,
                );
                s.return_call_helper(
                    $fallback::new(
                        &$p.callee,
                        &$p.this_value,
                        $(&$p.$arg,)*
                        &$p.caller_execution_realm,
                        &$p.caller_environment,
                        &program,
                    ),
                    self.runtime_helper_base()?,
                    &mut f,
                );
                program.clear(&mut f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                result.emit(&mut f);
                result.clear(&mut f);
                $p.release(&mut f);
                f.instruction(&Instruction::End);
                Ok(self.finish_function(f))
            }
        }
    };
}

guarded_string_helper!(
    compile_string_guarded_index_of1_helper,
    StringGuardedIndexOf1Parameters,
    StringPrototypeIndexOf,
    LocalCall1Arguments[first],
    emit_guarded_string_index_of_1[&p.first],
    p
);
guarded_string_helper!(
    compile_string_guarded_slice1_helper,
    StringGuardedSlice1Parameters,
    StringPrototypeSlice,
    LocalCall1Arguments [first],
    emit_guarded_string_slice [&p.first, None],
    p
);
guarded_string_helper!(
    compile_string_guarded_slice2_helper,
    StringGuardedSlice2Parameters,
    StringPrototypeSlice,
    LocalCall2Arguments [first, second],
    emit_guarded_string_slice [&p.first, Some(&p.second)],
    p
);
guarded_string_helper!(
    compile_string_guarded_trim0_helper,
    StringGuardedTrim0Parameters,
    StringPrototypeTrim,
    LocalCall0Arguments [],
    emit_guarded_string_trim_0 [],
    p
);
guarded_string_helper!(
    compile_string_guarded_to_lower_case0_helper,
    StringGuardedToLowerCase0Parameters,
    StringPrototypeToLowerCase,
    LocalCall0Arguments [],
    emit_latin1_to_lower_case [],
    p
);

#[cfg(test)]
mod tests;
