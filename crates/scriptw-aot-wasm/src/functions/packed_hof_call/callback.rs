use super::body::PackedHofBody;
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, PlannedLocalArgumentsEntry,
};
use crate::gc_types::{
    EqRefLocal, FunctionObject, GcLocal, I32Local, LocalArgumentsCallable, RealmRecord,
    WideLocalArgumentsCallable,
};

pub(super) enum CallbackInputs<'a> {
    Element {
        element: &'a ValueLocals,
        index: I32Local,
        receiver: &'a ValueLocals,
    },
    Reduce {
        accumulator: &'a ValueLocals,
        element: &'a ValueLocals,
        index: I32Local,
        receiver: &'a ValueLocals,
    },
}

pub(super) enum HofCallbackPlan<'a> {
    Inline(PackedHofBody),
    Direct(&'a WasmFunctionMeta, &'a PlannedLocalArgumentsEntry),
}

impl<'a> HofCallbackPlan<'a> {
    pub(super) fn for_literal(
        builder: &FunctionBuilder<'_>,
        kind: PackedHof,
        id: &FunctionId,
        meta: &'a WasmFunctionMeta,
    ) -> Option<Self> {
        if let Some(body) =
            PackedHofBody::from_small_source(kind, meta).filter(|body| body.can_inline(builder))
        {
            return Some(Self::Inline(body));
        }
        if let Some(plan) = builder.functions.packed_hof_arrow(id) {
            if plan.parameters.len() <= kind.max_inline_parameters() {
                let body = PackedHofBody::Captured(plan.clone());
                if body.can_inline(builder) {
                    return Some(Self::Inline(body));
                }
            }
        }
        if builder.has_virtual_hof_parent(id) {
            return None;
        }
        // Other arrows keep their activation and call their P-local typed entry.
        let entry = meta.entry.local_arguments()?;
        let fits = match entry.arity() {
            LocalArgumentsArity::Narrow => {
                entry.counted_narrow_formals().is_none() && meta.length <= 2
            }
            LocalArgumentsArity::Wide => meta.length <= kind.max_direct_wide_parameters(),
            LocalArgumentsArity::Extended => false,
        };
        fits.then_some(Self::Direct(meta, entry))
    }

    pub(super) fn prepare(
        &self,
        builder: &mut FunctionBuilder<'_>,
        f: &mut Function,
    ) -> Result<PreparedCallback<'_>, EmitError> {
        match self {
            Self::Inline(body) => Ok(PreparedCallback::Inline(body)),
            Self::Direct(meta, entry) => {
                let s = builder.runtime_schema();
                let callable = s
                    .reserve_gc_local(f)
                    .initialize(builder.emit_function_value_payload(meta, f)?, f);
                let undefined = s.reserve_eqref_local(f);
                undefined.set_undefined(s, f);
                Ok(PreparedCallback::Direct {
                    entry,
                    callable,
                    realm: builder.load_current_realm(f),
                    undefined,
                    param_count: meta.length,
                })
            }
        }
    }
}

pub(super) enum PreparedCallback<'a> {
    Inline(&'a PackedHofBody),
    Direct {
        entry: &'a PlannedLocalArgumentsEntry,
        callable: GcLocal<FunctionObject>,
        realm: GcLocal<RealmRecord>,
        undefined: EqRefLocal,
        param_count: u64,
    },
}

impl PreparedCallback<'_> {
    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        inputs: CallbackInputs<'_>,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let (entry, callable, realm, undefined, param_count) = match self {
            Self::Inline(body) => return body.emit(builder, inputs, output, f),
            Self::Direct {
                entry,
                callable,
                realm,
                undefined,
                param_count,
            } => (entry, callable, realm, undefined, *param_count),
        };
        let s = builder.runtime_schema();
        let needs_index = match (entry.arity(), &inputs) {
            (LocalArgumentsArity::Narrow, CallbackInputs::Element { .. }) => param_count == 2,
            (LocalArgumentsArity::Narrow, CallbackInputs::Reduce { .. }) => false,
            (LocalArgumentsArity::Wide, _) => true,
            (LocalArgumentsArity::Extended, _) => unreachable!("extended arity is not admitted"),
        };
        let index_value = needs_index.then(|| {
            let index = match &inputs {
                CallbackInputs::Element { index, .. } | CallbackInputs::Reduce { index, .. } => {
                    *index
                }
            };
            let packed = s.reserve_eqref_local(f);
            index.load(f);
            f.instruction(&Instruction::I32Const(0x4000_0000));
            f.instruction(&Instruction::I32LtU);
            f.instruction(&Instruction::If(BlockType::Result(ValType::Ref(
                wasm_encoder::RefType::EQREF,
            ))));
            index.load(f);
            f.instruction(&Instruction::RefI31);
            f.instruction(&Instruction::Else);
            let bits = s.reserve_i64_local(f);
            index.load(f);
            f.instruction(&Instruction::F64ConvertI32U);
            f.instruction(&Instruction::I64ReinterpretF64);
            bits.store(f);
            let _ = s
                .struct_type::<crate::gc_types::BoxedNumber>()
                .construct((crate::gc_types::GcOperand::i64_local(bits),), f);
            s.release_i64_local(bits, f);
            f.instruction(&Instruction::End);
            packed.store(f);
            packed
        });
        let element_eq = s.reserve_eqref_local(f);
        let mut accumulator_eq = None;
        let mut receiver_eq = None;
        match &inputs {
            CallbackInputs::Element {
                element, receiver, ..
            } => {
                builder.emit_pack_value_to_eqref(element, &element_eq, f);
                if entry.arity() == LocalArgumentsArity::Wide {
                    let eq = s.reserve_eqref_local(f);
                    builder.emit_pack_ref_value_to_eqref(receiver, &eq, f);
                    receiver_eq = Some(eq);
                }
            }
            CallbackInputs::Reduce {
                accumulator,
                element,
                receiver,
                ..
            } => {
                let acc = s.reserve_eqref_local(f);
                builder.emit_pack_value_to_eqref(accumulator, &acc, f);
                accumulator_eq = Some(acc);
                builder.emit_pack_value_to_eqref(element, &element_eq, f);
                if entry.arity() == LocalArgumentsArity::Wide {
                    let eq = s.reserve_eqref_local(f);
                    builder.emit_pack_ref_value_to_eqref(receiver, &eq, f);
                    receiver_eq = Some(eq);
                }
            }
        }
        let throwing = builder.can_emit_throwing_js_call();
        if throwing {
            let out_eq = s.reserve_eqref_local(f);
            match (entry.arity(), &accumulator_eq) {
                (LocalArgumentsArity::Narrow, None) => {
                    let args = [&element_eq, index_value.as_ref().unwrap_or(undefined)];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_eq(entry, s, &out_eq, f);
                }
                (LocalArgumentsArity::Narrow, Some(acc_eq)) => {
                    let args = [acc_eq, &element_eq];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_eq(entry, s, &out_eq, f);
                }
                (LocalArgumentsArity::Wide, None) => {
                    let index_value = index_value
                        .as_ref()
                        .expect("wide element call passes index");
                    let recv_eq = receiver_eq
                        .as_ref()
                        .expect("wide element call passes receiver");
                    let args = [&element_eq, index_value, recv_eq];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_eq(entry, s, &out_eq, f);
                }
                (LocalArgumentsArity::Wide, Some(acc_eq)) => {
                    let index_value = index_value.as_ref().expect("wide reduce call passes index");
                    let recv_eq = receiver_eq
                        .as_ref()
                        .expect("wide reduce call passes receiver");
                    let args = [acc_eq, &element_eq, index_value, recv_eq];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_eq(entry, s, &out_eq, f);
                }
                (LocalArgumentsArity::Extended, _) => {
                    unreachable!("extended arity is not admitted")
                }
            }
            builder.emit_unpack_eqref_fast_into_value(&out_eq, output, f);
            out_eq.release(f);
        } else {
            let result = s.reserve_completion(f);
            let helper_base = builder.runtime_helper_base()?;
            match (entry.arity(), &accumulator_eq) {
                (LocalArgumentsArity::Narrow, None) => {
                    let args = [&element_eq, index_value.as_ref().unwrap_or(undefined)];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_catching(entry, s, Some(helper_base), &result, f);
                }
                (LocalArgumentsArity::Narrow, Some(acc_eq)) => {
                    let args = [acc_eq, &element_eq];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_catching(entry, s, Some(helper_base), &result, f);
                }
                (LocalArgumentsArity::Wide, None) => {
                    let index_value = index_value
                        .as_ref()
                        .expect("wide element call passes index");
                    let recv_eq = receiver_eq
                        .as_ref()
                        .expect("wide element call passes receiver");
                    let args = [&element_eq, index_value, recv_eq];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_catching(entry, s, Some(helper_base), &result, f);
                }
                (LocalArgumentsArity::Wide, Some(acc_eq)) => {
                    let index_value = index_value.as_ref().expect("wide reduce call passes index");
                    let recv_eq = receiver_eq
                        .as_ref()
                        .expect("wide reduce call passes receiver");
                    let args = [acc_eq, &element_eq, index_value, recv_eq];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        callable,
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.call_planned_catching(entry, s, Some(helper_base), &result, f);
                }
                (LocalArgumentsArity::Extended, _) => {
                    unreachable!("extended arity is not admitted")
                }
            }
            builder.emit_propagate_pending_throw(&result, &[], f);
            output.copy_from(result.value(), f);
            result.clear(f);
        }
        if let Some(eq) = receiver_eq {
            eq.release(f);
        }
        if let Some(eq) = accumulator_eq {
            eq.release(f);
        }
        element_eq.release(f);
        if let Some(i) = index_value {
            i.release(f);
        }
        Ok(())
    }

    pub(super) fn clear(self, f: &mut Function) {
        if let Self::Direct {
            callable,
            realm,
            undefined,
            ..
        } = self
        {
            undefined.release(f);
            realm.clear(f);
            callable.clear(f);
        }
    }
}
