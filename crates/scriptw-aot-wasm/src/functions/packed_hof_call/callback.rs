use super::body::PackedHofBody;
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, PlannedLocalArgumentsEntry,
};
use crate::gc_types::{FunctionObject, GcLocal, I32Local, LocalArgumentsCallable, RealmRecord};

pub(super) enum HofCallbackPlan<'a> {
    Inline(PackedHofBody),
    Direct(&'a WasmFunctionMeta, &'a PlannedLocalArgumentsEntry),
}

impl<'a> HofCallbackPlan<'a> {
    pub(super) fn for_literal(
        builder: &FunctionBuilder<'_>,
        id: &FunctionId,
        meta: &'a WasmFunctionMeta,
    ) -> Option<Self> {
        if let Some(plan) = builder.functions.packed_hof_arrow(id) {
            let body = PackedHofBody::Captured(plan.clone());
            if body.can_inline(builder) {
                return Some(Self::Inline(body));
            }
        }
        if let Some(body) =
            PackedHofBody::from_small_source(meta).filter(|body| body.can_inline(builder))
        {
            return Some(Self::Inline(body));
        }
        // Other arrows keep their activation and call their P-local typed entry.
        let entry = meta.entry.local_arguments()?;
        (entry.arity() == LocalArgumentsArity::Narrow && (1..=2).contains(&meta.length))
            .then_some(Self::Direct(meta, entry))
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
                    takes_index: meta.length == 2,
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
        takes_index: bool,
    },
}

impl PreparedCallback<'_> {
    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        element: &ValueLocals,
        index: I32Local,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let (entry, callable, realm, undefined, takes_index) = match self {
            Self::Inline(body) => return body.emit(builder, element, index, output, f),
            Self::Direct {
                entry,
                callable,
                realm,
                undefined,
                takes_index,
            } => (entry, callable, realm, undefined, takes_index),
        };
        let s = builder.runtime_schema();
        let index_value = takes_index.then(|| {
            let number = s.reserve_value_local(f);
            index.load(f);
            f.instruction(&Instruction::F64ConvertI32U);
            f.instruction(&Instruction::I64ReinterpretF64);
            number.scalar().store(f);
            number.set_number(number.scalar(), f);
            number
        });
        let args = [element, index_value.as_ref().unwrap_or(undefined)];
        let inputs = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
            undefined,
            &args,
            realm,
            builder.current_program(),
        );
        let result = s.reserve_completion(f);
        result.store_call(inputs.emit_planned_call(callable, entry, s, f), f);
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
