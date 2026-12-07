use super::body::PackedHofBody;
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, PlannedLocalArgumentsEntry,
};
use crate::gc_types::{
    FunctionObject, GcLocal, I32Local, LocalArgumentsCallable, RealmRecord,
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
                let undefined = s.reserve_value_local(f);
                undefined.set_undefined(f);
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
        undefined: ValueLocals,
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
            let number = s.reserve_value_local(f);
            index.load(f);
            f.instruction(&Instruction::F64ConvertI32U);
            f.instruction(&Instruction::I64ReinterpretF64);
            number.scalar().store(f);
            number.set_number(number.scalar(), f);
            number
        });
        let throwing = builder.can_emit_throwing_js_call();
        if throwing {
            match (entry.arity(), inputs) {
                (LocalArgumentsArity::Narrow, CallbackInputs::Element { element, .. }) => {
                    let args = [element, index_value.as_ref().unwrap_or(undefined)];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.emit_planned_call_throwing(callable, entry, output, s, f);
                }
                (
                    LocalArgumentsArity::Narrow,
                    CallbackInputs::Reduce {
                        accumulator,
                        element,
                        ..
                    },
                ) => {
                    let args = [accumulator, element];
                    let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.emit_planned_call_throwing(callable, entry, output, s, f);
                }
                (
                    LocalArgumentsArity::Wide,
                    CallbackInputs::Element {
                        element, receiver, ..
                    },
                ) => {
                    let index_value = index_value
                        .as_ref()
                        .expect("wide element call passes index");
                    let args = [element, index_value, receiver];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.emit_planned_call_throwing(callable, entry, output, s, f);
                }
                (
                    LocalArgumentsArity::Wide,
                    CallbackInputs::Reduce {
                        accumulator,
                        element,
                        receiver,
                        ..
                    },
                ) => {
                    let index_value = index_value.as_ref().expect("wide reduce call passes index");
                    let args = [accumulator, element, index_value, receiver];
                    let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                        undefined,
                        &args,
                        realm,
                        builder.current_program(),
                    );
                    call.emit_planned_call_throwing(callable, entry, output, s, f);
                }
                (LocalArgumentsArity::Extended, _) => {
                    unreachable!("extended arity is not admitted")
                }
            }
            if let Some(i) = index_value {
                i.clear(f);
            }
            return Ok(());
        }
        let result = s.reserve_completion(f);
        let helper_base = builder.runtime_helper_base()?;
        match (entry.arity(), inputs) {
            (LocalArgumentsArity::Narrow, CallbackInputs::Element { element, .. }) => {
                let args = [element, index_value.as_ref().unwrap_or(undefined)];
                let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                    undefined,
                    &args,
                    realm,
                    builder.current_program(),
                );
                call.emit_planned_call_catching(callable, entry, &result, s, helper_base, f);
            }
            (
                LocalArgumentsArity::Narrow,
                CallbackInputs::Reduce {
                    accumulator,
                    element,
                    ..
                },
            ) => {
                let args = [accumulator, element];
                let call = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
                    undefined,
                    &args,
                    realm,
                    builder.current_program(),
                );
                call.emit_planned_call_catching(callable, entry, &result, s, helper_base, f);
            }
            (
                LocalArgumentsArity::Wide,
                CallbackInputs::Element {
                    element, receiver, ..
                },
            ) => {
                let index_value = index_value
                    .as_ref()
                    .expect("wide element call passes index");
                let args = [element, index_value, receiver];
                let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                    undefined,
                    &args,
                    realm,
                    builder.current_program(),
                );
                call.emit_planned_call_catching(callable, entry, &result, s, helper_base, f);
            }
            (
                LocalArgumentsArity::Wide,
                CallbackInputs::Reduce {
                    accumulator,
                    element,
                    receiver,
                    ..
                },
            ) => {
                let index_value = index_value.as_ref().expect("wide reduce call passes index");
                let args = [accumulator, element, index_value, receiver];
                let call = LocalArgumentCallInputs::<WideLocalArgumentsCallable>::call(
                    undefined,
                    &args,
                    realm,
                    builder.current_program(),
                );
                call.emit_planned_call_catching(callable, entry, &result, s, helper_base, f);
            }
            (LocalArgumentsArity::Extended, _) => unreachable!("extended arity is not admitted"),
        }
        if let Some(i) = index_value {
            i.clear(f);
        }
        builder.emit_propagate_pending_throw(&result, &[], f);
        output.copy_from(result.value(), f);
        result.clear(f);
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
            undefined.clear(f);
            realm.clear(f);
            callable.clear(f);
        }
    }
}
