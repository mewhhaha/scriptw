//! Published local entries consume borrowed packed `EqRef` operands without an argv.
use super::runtime_dispatch::{emit_callable_code, emit_native_code_i32, NativeCallerBoundary};
use super::*;
use crate::gc_types::{
    CompletionLocals, CountedNarrowCallable, EqRefLocal, ExecutableCode, ExecutableCodeSchema,
    ExtendedLocalArgumentsCallable, FunctionLocal, FunctionObject, GcEqEntryRole, GcLocal,
    GcNullability, I32Local, LocalArgumentsCallable, Nullable, ProgramInstanceLocals, RealmRecord,
    RuntimeSchema, ValueArray, ValueLocals, WideLocalArgumentsCallable,
};
use crate::runtime_helpers::RuntimeHelperFunctionBase;

/// Each typed role owns the matching physical entry field and argument extent.
pub(crate) trait LocalArgumentsCallableRole: GcEqEntryRole + Sized {
    const ARITY: LocalArgumentsArity;
    const COUNTED_NARROW: bool;
    fn load_optional_entry(
        code: &GcLocal<ExecutableCode>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> FunctionLocal<Self, Nullable>;
}

macro_rules! local_arguments_role {
    ($role:ident, $arity:ident, $field:ident, $counted:expr) => {
        impl LocalArgumentsCallableRole for $role {
            const ARITY: LocalArgumentsArity = LocalArgumentsArity::$arity;
            const COUNTED_NARROW: bool = $counted;
            fn load_optional_entry(
                code: &GcLocal<ExecutableCode>,
                schema: &RuntimeSchema,
                function: &mut Function,
            ) -> FunctionLocal<Self, Nullable> {
                schema
                    .reserve_function_local::<Self, Nullable>(function)
                    .initialize(
                        schema
                            .field(ExecutableCodeSchema::$field)
                            .read(code, schema, function)
                            .callable(),
                        function,
                    )
            }
        }
    };
}
local_arguments_role!(LocalArgumentsCallable, Narrow, LOCAL_ARGUMENTS_ENTRY, false);
local_arguments_role!(CountedNarrowCallable, Narrow, COUNTED_NARROW_ENTRY, true);
local_arguments_role!(
    WideLocalArgumentsCallable,
    Wide,
    WIDE_LOCAL_ARGUMENTS_ENTRY,
    false
);
local_arguments_role!(
    ExtendedLocalArgumentsCallable,
    Extended,
    EXTENDED_LOCAL_ARGUMENTS_ENTRY,
    false
);

fn unpack_eqref_with_helper(
    source: &EqRefLocal,
    output: &ValueLocals,
    schema: &RuntimeSchema,
    helper_base: Option<RuntimeHelperFunctionBase>,
    f: &mut Function,
) {
    if let Some(base) = helper_base {
        schema
            .call_helper(
                crate::runtime_helpers::PackedEqUnpackArguments::new(source),
                base,
                f,
            )
            .store(output, f);
    } else {
        crate::gc_types::unpack_eqref_into_value(source, output, schema, f);
    }
}

/// Local callers pass the actual packed values only. Missing lanes are padded
/// with `packed_undefined` while the wide ABI carries the original count and
/// nullable vector.
pub(crate) struct LocalArgumentCallInputs<'a, R: LocalArgumentsCallableRole> {
    callee: &'a GcLocal<FunctionObject>,
    this_value: &'a EqRefLocal,
    new_target: Option<&'a EqRefLocal>,
    arguments: &'a [&'a EqRefLocal],
    wide_projection: Option<(I32Local, &'a GcLocal<ValueArray, Nullable>)>,
    caller_realm: &'a GcLocal<RealmRecord>,
    calling_program: &'a ProgramInstanceLocals,
    role: std::marker::PhantomData<R>,
}

impl<'a, R: LocalArgumentsCallableRole> LocalArgumentCallInputs<'a, R> {
    pub(crate) fn new(
        callee: &'a GcLocal<FunctionObject>,
        this_value: &'a EqRefLocal,
        new_target: &'a EqRefLocal,
        arguments: &'a [&'a EqRefLocal],
        caller_realm: &'a GcLocal<RealmRecord>,
        program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(
            arguments.len() <= R::ARITY.slot_count(),
            "typed argument extent validated before emission"
        );
        Self {
            callee,
            this_value,
            new_target: Some(new_target),
            arguments,
            wide_projection: None,
            caller_realm,
            calling_program: program,
            role: std::marker::PhantomData,
        }
    }

    pub(crate) fn call(
        callee: &'a GcLocal<FunctionObject>,
        this_value: &'a EqRefLocal,
        arguments: &'a [&'a EqRefLocal],
        caller_realm: &'a GcLocal<RealmRecord>,
        program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(
            arguments.len() <= R::ARITY.slot_count(),
            "typed argument extent validated before emission"
        );
        Self {
            callee,
            this_value,
            new_target: None,
            arguments,
            wide_projection: None,
            caller_realm,
            calling_program: program,
            role: std::marker::PhantomData,
        }
    }

    pub(crate) fn call_planned_eq(
        self,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        output: &EqRefLocal,
        f: &mut Function,
    ) {
        assert_eq!(
            entry.arity(),
            R::ARITY,
            "direct local entry has the validated argument extent"
        );
        assert_eq!(entry.counted_narrow_formals().is_some(), R::COUNTED_NARROW);
        self.emit(schema, f);
        output.store_eq_call(schema.call_local_arguments_entry(entry, f), f);
    }

    pub(crate) fn call_planned_value(
        self,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(f);
        self.call_planned_eq(entry, schema, &packed, f);
        unpack_eqref_with_helper(&packed, output, schema, helper_base, f);
        packed.release(f);
    }

    pub(crate) fn call_planned_catching(
        self,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        destination: &CompletionLocals,
        f: &mut Function,
    ) {
        assert_eq!(
            entry.arity(),
            R::ARITY,
            "direct local entry has the validated argument extent"
        );
        assert_eq!(entry.counted_narrow_formals().is_some(), R::COUNTED_NARROW);
        schema.emit_eq_call_catching(destination, helper_base, f, |f| {
            self.emit(schema, f);
            schema.call_local_arguments_entry(entry, f)
        });
    }

    pub(crate) fn call_published_eq(
        self,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        output: &EqRefLocal,
        f: &mut Function,
    ) {
        if R::COUNTED_NARROW {
            self.emit(schema, f);
            output.store_eq_call(schema.call_eq_reference(entry, f), f);
            return;
        }
        let code = emit_callable_code(self.callee, schema, f);
        self.call_published_with_code_eq(&code, entry, schema, output, f);
        code.clear(f);
    }

    pub(crate) fn call_published_with_code_eq(
        self,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        output: &EqRefLocal,
        f: &mut Function,
    ) {
        if R::COUNTED_NARROW {
            self.emit(schema, f);
            output.store_eq_call(schema.call_eq_reference(entry, f), f);
            return;
        }
        // Catch boundaries (`open_js_throw_catch_region`, `emit_eq_call_catching`,
        // `call_published_with_code_catching`, `call_*_helper_catching`) save and
        // restore `active_source_function` on `$t0` unwind, so direct calls need
        // no per-site `try_table (catch_all_ref)`.
        let boundary = NativeCallerBoundary::enter_published_local(self.callee, code, schema, f);
        self.emit(schema, f);
        output.store_eq_call(schema.call_eq_reference(entry, f), f);
        boundary.restore(schema, f);
    }

    pub(crate) fn call_published_value(
        self,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(f);
        self.call_published_eq(entry, schema, &packed, f);
        unpack_eqref_with_helper(&packed, output, schema, helper_base, f);
        packed.release(f);
    }

    pub(crate) fn call_published_with_code_value(
        self,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(f);
        self.call_published_with_code_eq(code, entry, schema, &packed, f);
        unpack_eqref_with_helper(&packed, output, schema, helper_base, f);
        packed.release(f);
    }

    pub(crate) fn call_published_catching(
        self,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        destination: &CompletionLocals,
        f: &mut Function,
    ) {
        if R::COUNTED_NARROW {
            schema.emit_eq_call_catching(destination, helper_base, f, |f| {
                self.emit(schema, f);
                schema.call_eq_reference(entry, f)
            });
            return;
        }
        let code = emit_callable_code(self.callee, schema, f);
        self.call_published_with_code_catching(&code, entry, schema, helper_base, destination, f);
        code.clear(f);
    }

    pub(crate) fn call_published_with_code_catching(
        self,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        destination: &CompletionLocals,
        f: &mut Function,
    ) {
        if R::COUNTED_NARROW {
            schema.emit_eq_call_catching(destination, helper_base, f, |f| {
                self.emit(schema, f);
                schema.call_eq_reference(entry, f)
            });
            return;
        }
        let saved_active_fn = schema.save_active_source_function_nullable(f);
        let boundary = NativeCallerBoundary::enter_published_local(self.callee, code, schema, f);
        let saved_realm = schema.save_current_realm_nullable(f);
        let saved_counted_depth = f.active_counted_call_depth().map(|depth_global| {
            let saved = schema.reserve_i32_local(f);
            f.instruction(&Instruction::GlobalGet(depth_global));
            saved.store(f);
            (depth_global, saved)
        });
        let packed = schema.reserve_eqref_local(f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        f.instruction(&Instruction::Block(BlockType::Empty));
        f.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[
                wasm_encoder::Catch::One {
                    tag: schema.js_exception_tag_index(),
                    label: 0,
                },
                wasm_encoder::Catch::AllRef { label: 1 },
            ]),
        ));
        self.emit(schema, f);
        packed.store_eq_call(schema.call_eq_reference(entry, f), f);
        f.instruction(&Instruction::End); // try_table
        unpack_eqref_with_helper(&packed, destination.value(), schema, helper_base, f);
        destination.set_kind(crate::emit::CompletionKind::Normal, f);
        destination.target().set_constant(0, f);
        f.branch_to_label(done);
        f.instruction(&Instruction::End); // $caught_js (label 0)
        f.rarely_reached();
        schema.restore_current_realm_nullable(&saved_realm, f);
        schema.restore_active_source_function_nullable(&saved_active_fn, f);
        if let Some((depth_global, saved)) = saved_counted_depth {
            saved.load(f);
            f.instruction(&Instruction::GlobalSet(depth_global));
        }
        schema.emit_take_caught_js_exception_into_completion(helper_base, destination, f);
        f.branch_to_label(done);
        f.instruction(&Instruction::End); // $unwind_other (label 1, result exnref)
        f.rarely_reached();
        boundary.restore_in_place(schema, f);
        f.instruction(&Instruction::ThrowRef);
        f.instruction(&Instruction::End); // $done
        packed.release(f);
        if let Some((_, saved)) = saved_counted_depth {
            schema.release_i32_local(saved, f);
        }
        saved_realm.clear(f);
        boundary.restore(schema, f);
        saved_active_fn.clear(f);
    }

    pub(crate) fn return_call_planned(
        self,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) {
        assert_eq!(
            entry.arity(),
            R::ARITY,
            "direct local tail entry has the validated argument extent"
        );
        assert_eq!(entry.counted_narrow_formals().is_some(), R::COUNTED_NARROW);
        self.emit(schema, f);
        entry.emit_return_call_instruction(f);
    }

    pub(crate) fn return_call_published(
        self,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) {
        if R::COUNTED_NARROW {
            self.emit(schema, f);
            entry.load(f);
            f.instruction(&Instruction::ReturnCallRef(R::SIGNATURE.type_index()));
            return;
        }
        let code = emit_callable_code(self.callee, schema, f);
        self.return_call_published_with_code(&code, entry, schema, f);
        code.clear(f);
    }

    pub(crate) fn return_call_published_with_code(
        self,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) {
        if !R::COUNTED_NARROW {
            // Every native typed-local entry is opaque. Source entries own their
            // activations and can still be entered via a proper tail call.
            emit_native_code_i32(code, schema, f);
            f.instruction(&Instruction::If(BlockType::Empty));
            let previous = schema
                .reserve_gc_local(f)
                .initialize(schema.load_active_source_function(f), f);
            schema.replace_active_source_function(self.callee, f);
            let packed = schema.reserve_eqref_local(f);
            self.emit(schema, f);
            packed.store_eq_call(schema.call_eq_reference(entry, f), f);
            schema.replace_active_source_function(&previous, f);
            previous.clear(f);
            packed.load(f);
            packed.release(f);
            f.instruction(&Instruction::Return);
            f.instruction(&Instruction::End);
        }
        self.emit(schema, f);
        entry.load(f);
        f.instruction(&Instruction::ReturnCallRef(R::SIGNATURE.type_index()));
    }

    fn emit(&self, schema: &RuntimeSchema, function: &mut Function) {
        self.callee.load(schema, function);
        self.this_value.load(function);
        if R::COUNTED_NARROW {
            function.instruction(&Instruction::I32Const(self.arguments.len() as i32));
        }
        match self.new_target {
            Some(new_target) => new_target.load(function),
            None => {
                let _ = schema.packed_undefined(function);
            }
        }
        for argument in self.arguments {
            argument.load(function);
        }
        for _ in self.arguments.len()..R::ARITY.slot_count() {
            let _ = schema.packed_undefined(function);
        }
        if R::ARITY.projection_parameters().is_some() {
            match self.wide_projection {
                Some((count, vector)) => {
                    count.load(function);
                    vector.load(schema, function);
                }
                None => {
                    function.instruction(&Instruction::I32Const(self.arguments.len() as i32));
                    function.instruction(&Instruction::RefNull(
                        schema
                            .reference_type::<ValueArray>(GcNullability::Nullable)
                            .heap_type,
                    ));
                }
            }
        }
        self.caller_realm.load(schema, function);
        self.calling_program.reference(schema, function);
    }
}

impl<'a> LocalArgumentCallInputs<'a, WideLocalArgumentsCallable> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_wide(
        callee: &'a GcLocal<FunctionObject>,
        this_value: &'a EqRefLocal,
        new_target: &'a EqRefLocal,
        arguments: &'a [&'a EqRefLocal],
        argument_count: I32Local,
        argument_vector: &'a GcLocal<ValueArray, Nullable>,
        caller_realm: &'a GcLocal<RealmRecord>,
        program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(
            arguments.len() <= WideLocalArgumentsCallable::ARITY.slot_count(),
            "typed argument extent validated before emission"
        );
        Self {
            callee,
            this_value,
            new_target: Some(new_target),
            arguments,
            wide_projection: Some((argument_count, argument_vector)),
            caller_realm,
            calling_program: program,
            role: std::marker::PhantomData,
        }
    }
}

impl<'a> LocalArgumentCallInputs<'a, CountedNarrowCallable> {
    pub(crate) fn new_counted_narrow(
        callee: &'a GcLocal<FunctionObject>,
        this_value: &'a EqRefLocal,
        new_target: &'a EqRefLocal,
        arguments: &'a [&'a EqRefLocal],
        caller_realm: &'a GcLocal<RealmRecord>,
        program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(
            arguments.len() <= CountedNarrowCallable::ARITY.slot_count(),
            "typed argument extent validated before emission"
        );
        Self {
            callee,
            this_value,
            new_target: Some(new_target),
            arguments,
            wide_projection: None,
            caller_realm,
            calling_program: program,
            role: std::marker::PhantomData,
        }
    }
}
