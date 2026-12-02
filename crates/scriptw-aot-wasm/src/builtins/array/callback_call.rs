use super::*;
use crate::function_entry::{LocalArgumentsArity, LocalArgumentsCallableRole};
use crate::gc_types::{
    ExecutableCodeKind, ExecutableCodeSchema, ExtendedLocalArgumentsCallable,
    FunctionContextSchema, FunctionLocal, FunctionObject, FunctionObjectSchema, GcI32Constant,
    GcNullability, LocalArgumentsCallable, Nullable, RealmRecord, RuntimeSchema, ValueArray,
    WideLocalArgumentsCallable,
};

/// A checked callback's immutable JavaScript entry, rooted across the element
/// loop. Exotics and native code keep the general Call path, including its
/// native caller boundary and the live state of bound and Proxy calls.
pub(super) struct PreparedArrayCallback<'a> {
    callback: &'a ValueLocals,
    callable: GcLocal<FunctionObject, Nullable>,
    realm: GcLocal<RealmRecord, Nullable>,
    narrow: FunctionLocal<LocalArgumentsCallable, Nullable>,
    wide: FunctionLocal<WideLocalArgumentsCallable, Nullable>,
    extended: FunctionLocal<ExtendedLocalArgumentsCallable, Nullable>,
    dispatch: I32Local,
}

enum ArrayCallbackDispatch {
    Narrow = 0,
    Wide = 1,
    Extended = 2,
    Vector = 3,
}

impl FunctionBuilder<'_> {
    pub(super) fn emit_prepare_array_callback<'a>(
        &mut self,
        callback: &'a ValueLocals,
        f: &mut Function,
    ) -> PreparedArrayCallback<'a> {
        let s = self.runtime_schema();
        let prepared = PreparedArrayCallback {
            callback,
            callable: s.reserve_gc_local(f).initialize_null(s, f),
            realm: s.reserve_gc_local(f).initialize_null(s, f),
            narrow: s.reserve_function_local(f).initialize_null(f),
            wide: s.reserve_function_local(f).initialize_null(f),
            extended: s.reserve_function_local(f).initialize_null(f),
            dispatch: s.reserve_i32_local(f),
        };
        prepared
            .dispatch
            .set_constant(ArrayCallbackDispatch::Vector as i32, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let callable = s.reserve_non_null_gc_local(f).initialize(
            callback.sealed_reference_or_branch(s, self.local_branch_label(done), f),
            f,
        );
        let code = s.reserve_non_null_gc_local(f).initialize(
            s.field(FunctionObjectSchema::CODE)
                .read(&callable, s, f)
                .reference(),
            f,
        );
        s.field(ExecutableCodeSchema::KIND).read(&code, s, f);
        f.instruction(&Instruction::I32Const(
            ExecutableCodeKind::JavaScript.encode(),
        ));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(done, f);

        prepared.callable.replace(callable.load(s, f).nullable(), f);
        prepared.realm.replace(
            s.field(FunctionContextSchema::REALM)
                .read_top(
                    s.field(FunctionObjectSchema::CONTEXT)
                        .read(&callable, s, f)
                        .reference(),
                    f,
                )
                .reference()
                .nullable(),
            f,
        );
        // Publication installs at most one local-arguments role. Wide can
        // observe the actual count, while narrow and extended cannot.
        macro_rules! select_entry {
            ($local:ident, $field:ident, $dispatch:ident) => {
                prepared.$local.replace(
                    s.field(ExecutableCodeSchema::$field)
                        .read(&code, s, f)
                        .callable(),
                    f,
                );
                prepared.$local.load(f).is_null(f);
                f.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, f);
                prepared
                    .dispatch
                    .set_constant(ArrayCallbackDispatch::$dispatch as i32, f);
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            };
        }
        select_entry!(narrow, LOCAL_ARGUMENTS_ENTRY, Narrow);
        select_entry!(wide, WIDE_LOCAL_ARGUMENTS_ENTRY, Wide);
        prepared.extended.replace(
            s.field(ExecutableCodeSchema::EXTENDED_LOCAL_ARGUMENTS_ENTRY)
                .read(&code, s, f)
                .callable(),
            f,
        );
        f.instruction(&Instruction::I32Const(ArrayCallbackDispatch::Vector as i32));
        f.instruction(&Instruction::I32Const(
            ArrayCallbackDispatch::Extended as i32,
        ));
        prepared.extended.load(f).is_null(f);
        f.instruction(&Instruction::Select);
        prepared.dispatch.store(f);
        code.clear(f);
        callable.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        prepared
    }

    pub(super) fn emit_prepared_array_callback_call(
        &mut self,
        prepared: &PreparedArrayCallback<'_>,
        this_arg: &ValueLocals,
        arguments: &[&ValueLocals],
        pending: &CompletionLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let vector = self.open_frame(ControlFrameKind::Block, f);
        prepared.dispatch.load(f);
        f.instruction(&Instruction::I32Const(ArrayCallbackDispatch::Vector as i32));
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(vector, f);

        // Element reads may have run arbitrary code. Use the live caller
        // realm, and restore it even after an abrupt or proper-tail call.
        let caller_realm = self.load_current_realm(f);
        let realm = s
            .reserve_gc_local(f)
            .initialize(prepared.realm.load(s, f).require_non_null(f), f);
        self.replace_current_realm(&realm, f);
        realm.clear(f);

        let called = self.open_frame(ControlFrameKind::Block, f);
        let extended = self.open_frame(ControlFrameKind::Block, f);
        let wide = self.open_frame(ControlFrameKind::Block, f);
        let narrow = self.open_frame(ControlFrameKind::Block, f);
        prepared.dispatch.load(f);
        f.branch_table_to_labels(
            [narrow, wide].map(|target| self.local_branch_label(target)),
            self.local_branch_label(extended),
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_array_source_callback_call(
            prepared,
            &prepared.narrow,
            this_arg,
            arguments,
            &caller_realm,
            pending,
            f,
        );
        self.emit_branch_to_target(called, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_array_source_callback_call(
            prepared,
            &prepared.wide,
            this_arg,
            arguments,
            &caller_realm,
            pending,
            f,
        );
        self.emit_branch_to_target(called, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_array_source_callback_call(
            prepared,
            &prepared.extended,
            this_arg,
            arguments,
            &caller_realm,
            pending,
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.replace_current_realm(&caller_realm, f);
        caller_realm.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        self.emit_array_callback_vector_call(prepared.callback, this_arg, arguments, pending, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// Emit the registered local-arguments ABI after the JavaScript kind
    /// guard. Source entries install and retire their own caller activation.
    fn emit_array_source_callback_call<R: LocalArgumentsCallableRole>(
        &self,
        prepared: &PreparedArrayCallback<'_>,
        optional: &FunctionLocal<R, Nullable>,
        this_arg: &ValueLocals,
        arguments: &[&ValueLocals],
        caller_realm: &GcLocal<RealmRecord>,
        pending: &CompletionLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let entry = s
            .reserve_function_local(f)
            .initialize(optional.load(f).require_non_null(f), f);
        let arity = R::ARITY;
        let passed = if arity == LocalArgumentsArity::Narrow {
            &arguments[..arity.slot_count()]
        } else {
            arguments
        };
        assert!(passed.len() <= arity.slot_count());
        prepared.callable.load(s, f).require_non_null(f);
        this_arg.emit(f);
        emit_undefined(f); // newTarget
        for argument in passed {
            argument.emit(f);
        }
        for _ in passed.len()..arity.slot_count() {
            emit_undefined(f);
        }
        if arity.projection_parameters().is_some() {
            f.instruction(&Instruction::I32Const(passed.len() as i32));
            f.instruction(&Instruction::RefNull(
                s.reference_type::<ValueArray>(GcNullability::Nullable)
                    .heap_type,
            ));
        }
        caller_realm.load(s, f);
        self.current_program().reference(s, f);
        pending.store_call(s.call_reference(&entry, f), f);
        entry.clear(f);
    }
}

fn emit_undefined(f: &mut Function) {
    f.instruction(&Instruction::I32Const(ValueKind::Undefined.tag() as i32));
    f.instruction(&Instruction::I64Const(0));
    f.instruction(&Instruction::RefNull(
        wasm_encoder::RefType::EQREF.heap_type,
    ));
}

impl PreparedArrayCallback<'_> {
    pub(super) fn clear(self, schema: &RuntimeSchema, f: &mut Function) {
        schema.release_i32_local(self.dispatch, f);
        self.extended.clear(f);
        self.wide.clear(f);
        self.narrow.clear(f);
        self.realm.clear(f);
        self.callable.clear(f);
    }
}
