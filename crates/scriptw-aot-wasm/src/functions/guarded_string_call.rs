//! Fixed-arity primitive String calls keep their guards and saved-operand
//! dispatch in R. P only saves the evaluated operands and consumes the result.
use super::*;
use crate::gc_types::{
    CodeUnitArray, GcIndex, ProgramInstanceLocals, StringValue, StringValueSchema, ValueLocals,
};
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

        // `slice` and `indexOf` are also hot Array.prototype methods. When a
        // polymorphic receiver may be non-String (e.g. `visible.slice(0, n)` on
        // an Array), gate the String helper on `receiver.tag == String` in P so
        // Arrays dispatch directly without paying a wasted P->R miss into R.
        let gate_non_string = receiver_may_be_non_string
            && matches!(self, Self::Slice1 | Self::Slice2 | Self::IndexOf1)
            && !builder.compact_source_operations();
        if gate_non_string {
            receiver.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
            f.instruction(&Instruction::I32Eq);
            builder.open_frame(ControlFrameKind::If, f);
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
            (Self::EndsWith1, [first]) => call!(StringGuardedEndsWith1Arguments, first),
            (Self::Split1, [first]) => call!(StringGuardedSplit1Arguments, first),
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

        if gate_non_string {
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
        }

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
     $kernel:ident [$($kernel_arg:expr),*], $p:ident) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
                let s = self.runtime_schema();
                let mut f = self.begin_helper_body($parameters::ID);
                let $p = s.helper_parameters::<$parameters>(&mut f);
                let result = s.reserve_completion(&mut f);
                let done = self.open_frame(ControlFrameKind::Block, &mut f);
                let miss = self.open_frame(ControlFrameKind::Block, &mut f);
                self.rarely_taken(miss, &mut f);
                $p.this_value.tag().load(&mut f);
                f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                f.instruction(&Instruction::I32Ne);
                self.emit_branch_if_to_target(miss, &mut f);
                self.emit_realm_standard_builtin_or_branch(
                    &$p.callee,
                    StandardBuiltinId::$builtin,
                    &$p.caller_execution_realm,
                    miss,
                    &mut f,
                );
                let string = s.reserve_gc_local(&mut f).initialize(
                    $p.this_value.cast_reference::<StringValue>(s, &mut f),
                    &mut f,
                );
                self.$kernel(&string, $($kernel_arg,)* &result, miss, &mut f)?;
                string.clear(&mut f);
                result.target().set_constant(0, &mut f);
                self.emit_branch_to_target(done, &mut f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                f.rarely_reached();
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

guarded_string_helper!(
    compile_string_guarded_ends_with1_helper,
    StringGuardedEndsWith1Parameters,
    StringPrototypeEndsWith,
    LocalCall1Arguments[first],
    emit_guarded_string_ends_with_unit[&p.first],
    p
);
guarded_string_helper!(
    compile_string_guarded_split1_helper,
    StringGuardedSplit1Parameters,
    StringPrototypeSplit,
    LocalCall1Arguments[first],
    emit_guarded_string_split_1[&p.first],
    p
);

impl FunctionBuilder<'_> {
    /// A primitive String search value cannot be a RegExp or invoke coercion.
    /// With no endPosition, a single UTF-16 code unit needs only the last lane.
    fn emit_guarded_string_ends_with_unit(
        &mut self,
        string: &crate::gc_types::GcLocal<StringValue>,
        search: &ValueLocals,
        result: &crate::gc_types::CompletionLocals,
        miss: crate::emit::ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let needle = s.reserve_non_null_gc_local(f).initialize(
            search.sealed_reference_or_branch::<StringValue>(s, self.local_branch_label(miss), f),
            f,
        );
        let needle_units = s.reserve_non_null_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(&needle, s, f)
                .reference(),
            f,
        );
        needle.clear(f);
        let units = s.array_type::<CodeUnitArray>();
        units.length(&needle_units, s, f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let text = s.reserve_non_null_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(string, s, f)
                .reference(),
            f,
        );
        let end = s.reserve_i32_local(f);
        units.length(&text, s, f);
        end.store(f);
        end.load(f);
        f.instruction(&Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        end.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        end.store(f);
        units.read(&text, end, s, f);
        units.read(&needle_units, GcIndex::Constant(0), s, f);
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
        text.clear(f);
        needle_units.clear(f);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
