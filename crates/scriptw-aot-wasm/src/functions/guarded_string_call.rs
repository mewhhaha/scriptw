//! Fixed-arity primitive String calls keep their guards and saved-operand
//! dispatch in R. P only saves the evaluated operands and consumes the result.
use super::*;
use crate::gc_types::{EqRefLocal, GcIndex, ProgramInstanceLocals, StringValue, ValueLocals};
use crate::runtime_helpers::{
    HelperParameters, LocalCall0Arguments, LocalCall1Arguments, LocalCall2Arguments,
    StringGuardedEndsWith1Arguments, StringGuardedEndsWith1Parameters,
    StringGuardedIndexOf1Arguments, StringGuardedIndexOf1Parameters, StringGuardedSlice1Arguments,
    StringGuardedSlice1Parameters, StringGuardedSlice2Arguments, StringGuardedSlice2Parameters,
    StringGuardedSplit1Arguments, StringGuardedSplit1Parameters,
    StringGuardedToLowerCase0Arguments, StringGuardedToLowerCase0Parameters,
    StringGuardedTrim0Arguments, StringGuardedTrim0Parameters,
};

pub(super) enum GuardedStringCall {
    IndexOf1,
    EndsWith1,
    Split1,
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
            1 if matches(StringPrototypeEndsWith, "endsWith") => Some(Self::EndsWith1),
            1 if matches(StringPrototypeSplit, "split") => Some(Self::Split1),
            1 if matches(StringPrototypeSlice, "slice") => Some(Self::Slice1),
            2 if matches(StringPrototypeSlice, "slice") => Some(Self::Slice2),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_emit(
        self,
        builder: &mut FunctionBuilder<'_>,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        receiver_may_be_non_string: bool,
        arguments: &[TypedExpr],
        continuation: &CallContinuation,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        // The shared fallback is a continuing call. Proper tail calls keep
        // their ordinary transfer so custom methods can reuse the activation.
        if builder.is_pruned_for_size()
            || !matches!(continuation, CallContinuation::Continue)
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
        // `slice` and `indexOf` are also hot Array.prototype methods. When a
        // polymorphic receiver may be non-String (e.g. `visible.slice(0, n)` on
        // an Array), gate the String helper on `receiver.tag == String` in P so
        // Arrays dispatch directly without paying a wasted P->R miss into R.
        let gate_non_string = receiver_may_be_non_string
            && matches!(self, Self::Slice1 | Self::Slice2 | Self::IndexOf1)
            && !builder.compact_source_operations();

        macro_rules! call_eq {
            ($expected:expr, $arguments:ident, $callee_eq:expr, $receiver_eq:expr, $realm:expr $(, $arg:expr)*) => {
                builder.emit_call_eq_helper_expected_value_or_propagate(
                    $expected,
                    $arguments::new(
                        $callee_eq,
                        $receiver_eq,
                        $($arg,)*
                        $realm,
                        builder.current_environment(),
                        builder.current_program(),
                    ),
                    output,
                    f,
                )?
            };
        }

        if !gate_non_string {
            let mut saved = Vec::with_capacity(arguments.len());
            for argument in arguments {
                let arg_eq = s.reserve_eqref_local(f);
                builder.emit_compile_expr_to_packed_eq(argument, &arg_eq, f)?;
                saved.push(arg_eq);
            }
            let callee_eq = s.reserve_eqref_local(f);
            builder.emit_pack_ref_value_to_eqref(callee, &callee_eq, f);
            let receiver_eq = s.reserve_eqref_local(f);
            builder.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, f);
            let realm = builder.load_current_realm(f);
            match (self, saved.as_slice()) {
                (Self::IndexOf1, [first]) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::I31,
                        StringGuardedIndexOf1Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm,
                        first
                    )
                }
                (Self::EndsWith1, [first]) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::Boolean,
                        StringGuardedEndsWith1Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm,
                        first
                    )
                }
                (Self::Split1, [first]) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::Array,
                        StringGuardedSplit1Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm,
                        first
                    )
                }
                (Self::Slice1, [first]) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::String,
                        StringGuardedSlice1Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm,
                        first
                    )
                }
                (Self::Slice2, [first, second]) => call_eq!(
                    crate::gc_types::ExpectedEqKind::String,
                    StringGuardedSlice2Arguments,
                    &callee_eq,
                    &receiver_eq,
                    &realm,
                    first,
                    second
                ),
                (Self::Trim0, []) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::String,
                        StringGuardedTrim0Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm
                    )
                }
                (Self::ToLowerCase0, []) => {
                    call_eq!(
                        crate::gc_types::ExpectedEqKind::String,
                        StringGuardedToLowerCase0Arguments,
                        &callee_eq,
                        &receiver_eq,
                        &realm
                    )
                }
                _ => unreachable!("guarded String call has its nominated arity"),
            }
            realm.clear(f);
            receiver_eq.release(f);
            callee_eq.release(f);
            for arg_eq in saved.into_iter().rev() {
                arg_eq.release(f);
            }
            return Ok(true);
        }

        let mut saved = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = s.reserve_value_local(f);
            builder.compile_expr_to_value(argument, &value, f)?;
            builder.emit_propagate_current_throw_if_needed(f);
            saved.push(value);
        }

        receiver.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Eq);
        builder.open_frame(ControlFrameKind::If, f);

        let callee_eq = s.reserve_eqref_local(f);
        builder.emit_pack_ref_value_to_eqref(callee, &callee_eq, f);
        let receiver_eq = s.reserve_eqref_local(f);
        // Proved primitive String on this arm: direct reference copy.
        receiver_eq.copy_from(receiver.reference(), f);
        let mut arg_eqs = Vec::with_capacity(saved.len());
        for arg in &saved {
            let eq = s.reserve_eqref_local(f);
            builder.emit_pack_value_to_eqref(arg, &eq, f);
            arg_eqs.push(eq);
        }
        let realm = builder.load_current_realm(f);
        match (self, arg_eqs.as_slice()) {
            (Self::IndexOf1, [first]) => {
                call_eq!(
                    crate::gc_types::ExpectedEqKind::I31,
                    StringGuardedIndexOf1Arguments,
                    &callee_eq,
                    &receiver_eq,
                    &realm,
                    first
                )
            }
            (Self::Slice1, [first]) => {
                call_eq!(
                    crate::gc_types::ExpectedEqKind::String,
                    StringGuardedSlice1Arguments,
                    &callee_eq,
                    &receiver_eq,
                    &realm,
                    first
                )
            }
            (Self::Slice2, [first, second]) => call_eq!(
                crate::gc_types::ExpectedEqKind::String,
                StringGuardedSlice2Arguments,
                &callee_eq,
                &receiver_eq,
                &realm,
                first,
                second
            ),
            _ => unreachable!("gated guarded String call has its nominated arity"),
        }
        realm.clear(f);
        for eq in arg_eqs.into_iter().rev() {
            eq.release(f);
        }
        receiver_eq.release(f);
        callee_eq.release(f);

        f.instruction(&Instruction::Else);
        let args_refs: Vec<&ValueLocals> = saved.iter().collect();
        builder.emit_pre_evaluated_fallback_call(
            callee,
            receiver,
            &args_refs,
            continuation,
            output,
            f,
        )?;
        builder.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        for value in saved.into_iter().rev() {
            value.clear(f);
        }
        Ok(true)
    }
}

/// The helpers share primitive admission, the actual native-code
/// and defining-Realm guard, and exact-arity fallback with the saved operands.
macro_rules! guarded_string_helper {
    ($compile:ident, $parameters:ident, $builtin:ident,
     $fallback:ident [$($arg:ident),*],
     |$builder:ident, $p:ident, $string:ident, $result:ident, $miss:ident, $f:ident| $kernel:block) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
                let $builder = self;
                let s = $builder.runtime_schema();
                let mut $f = $builder.begin_helper_body($parameters::ID);
                let $p = s.helper_parameters::<$parameters>(&mut $f);
                let $result = s.reserve_completion(&mut $f);
                let done = $builder.open_frame(ControlFrameKind::Block, &mut $f);
                let $miss = $builder.open_frame(ControlFrameKind::Block, &mut $f);
                $builder.rarely_taken($miss, &mut $f);
                // Check receiver before the native Realm RefEq guard so non-String
                // receivers decline first (keeping BrIf ahead of RefEq).
                $p.this_value.test_reference::<StringValue>(s, &mut $f);
                $f.instruction(&Instruction::I32Eqz);
                $builder.emit_branch_if_to_target($miss, &mut $f);
                $builder.emit_realm_standard_builtin_eq_or_branch(
                    &$p.callee,
                    StandardBuiltinId::$builtin,
                    &$p.caller_execution_realm,
                    $miss,
                    &mut $f,
                );
                let $string = s.reserve_gc_local(&mut $f).initialize(
                    $p.this_value.cast_reference::<StringValue>(s, &mut $f),
                    &mut $f,
                );
                $kernel
                $string.clear(&mut $f);
                $result.target().set_constant(0, &mut $f);
                $builder.emit_branch_to_target(done, &mut $f);
                $builder.pop_control(ControlFrameKind::Block);
                $f.instruction(&Instruction::End);
                $f.rarely_reached();
                let program = ProgramInstanceLocals::bind(
                    s,
                    $p.caller_program.load(s, &mut $f),
                    &mut $f,
                );
                s.return_call_eq_helper(
                    $fallback::new(
                        &$p.callee,
                        &$p.this_value,
                        $(&$p.$arg,)*
                        &$p.caller_execution_realm,
                        &$p.caller_environment,
                        &program,
                    ),
                    $builder.runtime_helper_base()?,
                    &mut $f,
                );
                program.clear(&mut $f);
                $builder.pop_control(ControlFrameKind::Block);
                $f.instruction(&Instruction::End);
                $builder.emit_completion_return_values(&$result, &mut $f);
                $result.clear(&mut $f);
                $p.release(&mut $f);
                $f.instruction(&Instruction::End);
                Ok($builder.finish_function($f))
            }
        }
    };
}

guarded_string_helper!(
    compile_string_guarded_index_of1_helper,
    StringGuardedIndexOf1Parameters,
    StringPrototypeIndexOf,
    LocalCall1Arguments[first],
    |builder, p, string, result, miss, f| {
        let first_val = builder.runtime_schema().reserve_value_local(&mut f);
        builder.emit_unpack_eqref_expected_into_value(
            crate::gc_types::ExpectedEqKind::String,
            &p.first,
            &first_val,
            &mut f,
        );
        builder.emit_guarded_string_index_of_1(&string, &first_val, &result, miss, &mut f)?;
        first_val.clear(&mut f);
    }
);
guarded_string_helper!(
    compile_string_guarded_slice1_helper,
    StringGuardedSlice1Parameters,
    StringPrototypeSlice,
    LocalCall1Arguments[first],
    |builder, p, string, result, miss, f| {
        let first_val = builder.runtime_schema().reserve_value_local(&mut f);
        builder.emit_unpack_eqref_expected_into_value(
            crate::gc_types::ExpectedEqKind::I31,
            &p.first,
            &first_val,
            &mut f,
        );
        builder.emit_guarded_string_slice(&string, &first_val, None, &result, miss, &mut f)?;
        first_val.clear(&mut f);
    }
);
guarded_string_helper!(
    compile_string_guarded_slice2_helper,
    StringGuardedSlice2Parameters,
    StringPrototypeSlice,
    LocalCall2Arguments[first, second],
    |builder, p, string, result, miss, f| {
        let first_val = builder.runtime_schema().reserve_value_local(&mut f);
        builder.emit_unpack_eqref_expected_into_value(
            crate::gc_types::ExpectedEqKind::I31,
            &p.first,
            &first_val,
            &mut f,
        );
        let second_val = builder.runtime_schema().reserve_value_local(&mut f);
        builder.emit_unpack_eqref_expected_into_value(
            crate::gc_types::ExpectedEqKind::I31,
            &p.second,
            &second_val,
            &mut f,
        );
        builder.emit_guarded_string_slice(
            &string,
            &first_val,
            Some(&second_val),
            &result,
            miss,
            &mut f,
        )?;
        second_val.clear(&mut f);
        first_val.clear(&mut f);
    }
);
guarded_string_helper!(
    compile_string_guarded_trim0_helper,
    StringGuardedTrim0Parameters,
    StringPrototypeTrim,
    LocalCall0Arguments[],
    |builder, _p, string, result, miss, f| {
        builder.emit_guarded_string_trim_0(&string, &result, miss, &mut f)?;
    }
);
guarded_string_helper!(
    compile_string_guarded_to_lower_case0_helper,
    StringGuardedToLowerCase0Parameters,
    StringPrototypeToLowerCase,
    LocalCall0Arguments[],
    |builder, _p, string, result, miss, f| {
        builder.emit_latin1_to_lower_case(&string, &result, miss, &mut f)?;
    }
);
guarded_string_helper!(
    compile_string_guarded_ends_with1_helper,
    StringGuardedEndsWith1Parameters,
    StringPrototypeEndsWith,
    LocalCall1Arguments[first],
    |builder, p, string, result, miss, f| {
        builder.emit_guarded_string_ends_with_unit(&string, &p.first, &result, miss, &mut f)?;
    }
);
guarded_string_helper!(
    compile_string_guarded_split1_helper,
    StringGuardedSplit1Parameters,
    StringPrototypeSplit,
    LocalCall1Arguments[first],
    |builder, p, string, result, miss, f| {
        let first_val = builder.runtime_schema().reserve_value_local(&mut f);
        builder.emit_unpack_eqref_expected_into_value(
            crate::gc_types::ExpectedEqKind::String,
            &p.first,
            &first_val,
            &mut f,
        );
        builder.emit_guarded_string_split_1(&string, &first_val, &result, miss, &mut f)?;
        first_val.clear(&mut f);
    }
);

impl FunctionBuilder<'_> {
    /// A primitive String search value cannot be a RegExp or invoke coercion.
    /// With no endPosition, a single UTF-16 code unit needs only the last lane.
    fn emit_guarded_string_ends_with_unit(
        &mut self,
        string: &crate::gc_types::GcLocal<StringValue>,
        search: &EqRefLocal,
        result: &crate::gc_types::CompletionLocals,
        miss: crate::emit::ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let needle = s.reserve_non_null_gc_local(f).initialize(
            search.sealed_reference_or_branch::<StringValue>(s, self.local_branch_label(miss), f),
            f,
        );
        self.emit_string_length_i32(&needle, f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let end = s.reserve_i32_local(f);
        self.emit_string_length_i32(string, f);
        end.store(f);
        end.load(f);
        f.instruction(&Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        end.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        end.store(f);
        self.emit_string_code_unit_at_i32(string, end, f);
        self.emit_string_code_unit_at_i32(&needle, GcIndex::Constant(0), f);
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::Else);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::End);
        let found = s.reserve_i32_local(f);
        found.store(f);
        result.value().set_boolean(found, f);
        result.set_normal(result.value(), f);
        s.release_i32_local(found, f);
        s.release_i32_local(end, f);
        needle.clear(f);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
