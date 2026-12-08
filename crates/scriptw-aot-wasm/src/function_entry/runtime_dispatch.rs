//! The concrete callable owns its typed executable references.

use super::*;
use crate::gc_types::{
    AsyncCallable, AsyncGeneratorCallable, CompletionLocals, ExecutableCode, ExecutableCodeSchema,
    FunctionLocal, FunctionObject, FunctionObjectSchema, GcCallResult, GcFunctionRole,
    GcI32Constant, GcLocal, GeneratorCallable, Nullable, OrdinaryCallable, RuntimeSchema,
    ValueLocals,
};

pub(crate) struct RuntimeFunctionEntryDispatch {
    callable: GcLocal<FunctionObject>,
    code: GcLocal<ExecutableCode>,
}

const FORWARDING_NATIVE_CALLERS: [StandardBuiltinId; 4] = [
    StandardBuiltinId::FunctionPrototypeCall,
    StandardBuiltinId::FunctionPrototypeApply,
    StandardBuiltinId::ReflectApply,
    StandardBuiltinId::EvalFunction,
];

const _: () = {
    let locals = NativeLocalArgumentsBuiltin::ALL;
    let mut local_index = 0;
    while local_index < locals.len() {
        let mut forwarding_index = 0;
        while forwarding_index < FORWARDING_NATIVE_CALLERS.len() {
            assert!(
                locals[local_index].builtin() as u16
                    != FORWARDING_NATIVE_CALLERS[forwarding_index] as u16,
                "local argument entries cannot publish a forwarding intrinsic"
            );
            forwarding_index += 1;
        }
        local_index += 1;
    }
};

macro_rules! runtime_completion_entry {
    ($entry:ident, $role:ident, $inputs:ident) => {
        pub(crate) struct $entry {
            callable: GcLocal<FunctionObject>,
            code: FunctionLocal<$role>,
        }
        impl $entry {
            pub(crate) fn function_object(&self) -> &GcLocal<FunctionObject> {
                &self.callable
            }
            pub(crate) fn emit_call(
                &self,
                inputs: $inputs<'_>,
                schema: &RuntimeSchema,
                function: &mut Function,
            ) -> GcCallResult {
                inputs.emit(&self.callable, schema, function);
                schema.call_completion_reference(&self.code, function)
            }
            fn clear(self, function: &mut Function) {
                self.code.clear(function);
                self.callable.clear(function);
            }
        }
    };
}
pub(crate) struct RuntimeOrdinaryBodyEntry {
    callable: GcLocal<FunctionObject>,
    code: FunctionLocal<OrdinaryCallable>,
}
impl RuntimeOrdinaryBodyEntry {
    pub(crate) fn function_object(&self) -> &GcLocal<FunctionObject> {
        &self.callable
    }
    pub(crate) fn emit_call_throwing(
        &self,
        inputs: OrdinaryBodyInputs<'_>,
        helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        output: &ValueLocals,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        // Catch boundaries save and restore `active_source_function` on `$t0`
        // unwind, so direct throwing calls need no per-site `try_table`.
        let boundary = NativeCallerBoundary::enter(&self.callable, schema, function);
        let packed = schema.reserve_eqref_local(function);
        inputs.emit(&self.callable, schema, function);
        packed.store_eq_call(schema.call_eq_reference(&self.code, function), function);
        boundary.restore(schema, function);
        if let Some(base) = helper_base {
            schema
                .call_helper(
                    crate::runtime_helpers::PackedEqUnpackArguments::new(&packed),
                    base,
                    function,
                )
                .store(output, function);
        } else {
            crate::gc_types::unpack_eqref_into_value(&packed, output, schema, function);
        }
        packed.release(function);
    }
    pub(crate) fn emit_call_catching(
        &self,
        inputs: OrdinaryBodyInputs<'_>,
        destination: &CompletionLocals,
        schema: &RuntimeSchema,
        runtime_helper_base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        function: &mut Function,
    ) {
        let saved_active_fn = schema.save_active_source_function_nullable(function);
        let saved_realm = schema.save_current_realm_nullable(function);
        let boundary = NativeCallerBoundary::enter(&self.callable, schema, function);
        let saved_counted_depth = function.active_counted_call_depth().map(|depth_global| {
            let saved = schema.reserve_i32_local(function);
            function.instruction(&Instruction::GlobalGet(depth_global));
            saved.store(function);
            (depth_global, saved)
        });
        let packed = schema.reserve_eqref_local(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        let done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[
                wasm_encoder::Catch::One {
                    tag: schema.js_exception_tag_index(),
                    label: 0,
                },
                wasm_encoder::Catch::AllRef { label: 1 },
            ]),
        ));
        inputs.emit(&self.callable, schema, function);
        packed.store_eq_call(schema.call_eq_reference(&self.code, function), function);
        function.instruction(&Instruction::End); // try_table
        schema
            .call_helper(
                crate::runtime_helpers::PackedEqUnpackArguments::new(&packed),
                runtime_helper_base,
                function,
            )
            .store(destination.value(), function);
        destination.set_kind(crate::emit::CompletionKind::Normal, function);
        destination.target().set_constant(0, function);
        function.branch_to_label(done);
        function.instruction(&Instruction::End); // $caught_js (label 0)
        function.rarely_reached();
        schema.restore_current_realm_nullable(&saved_realm, function);
        schema.restore_active_source_function_nullable(&saved_active_fn, function);
        if let Some((depth_global, saved)) = saved_counted_depth {
            saved.load(function);
            function.instruction(&Instruction::GlobalSet(depth_global));
        }
        schema.emit_take_caught_js_exception_into_completion(
            Some(runtime_helper_base),
            destination,
            function,
        );
        function.branch_to_label(done);
        function.instruction(&Instruction::End); // $unwind_other (label 1, result exnref)
        function.rarely_reached();
        boundary.restore_in_place(schema, function);
        function.instruction(&Instruction::ThrowRef);
        function.instruction(&Instruction::End); // $done
        packed.release(function);
        if let Some((_, saved)) = saved_counted_depth {
            schema.release_i32_local(saved, function);
        }
        boundary.restore(schema, function);
        saved_realm.clear(function);
        saved_active_fn.clear(function);
    }
    pub(crate) fn emit_return_call(
        &self,
        inputs: OrdinaryBodyInputs<'_>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        emit_opaque_native_caller(&self.callable, schema, function);
        function.instruction(&Instruction::If(BlockType::Empty));
        // A native body can return or throw abruptly at any internal leaf. Keep
        // its caller boundary around that whole body and restore it on both
        // normal return and exception unwind.
        let boundary = NativeCallerBoundary::enter(&self.callable, schema, function);
        let packed = schema.reserve_eqref_local(function);
        inputs.emit(&self.callable, schema, function);
        packed.store_eq_call(schema.call_eq_reference(&self.code, function), function);
        boundary.restore(schema, function);
        packed.load(function);
        packed.release(function);
        function.instruction(&Instruction::Return);
        function.instruction(&Instruction::End);
        inputs.emit(&self.callable, schema, function);
        self.code.load(function);
        function.instruction(&Instruction::ReturnCallRef(
            OrdinaryCallable::SIGNATURE.type_index(),
        ));
    }
    fn clear(self, function: &mut Function) {
        self.code.clear(function);
        self.callable.clear(function);
    }
}
runtime_completion_entry!(
    RuntimeGeneratorBodyEntry,
    GeneratorCallable,
    GeneratorBodyInputs
);
runtime_completion_entry!(RuntimeAsyncBodyEntry, AsyncCallable, AsyncBodyInputs);
runtime_completion_entry!(
    RuntimeAsyncGeneratorBodyEntry,
    AsyncGeneratorCallable,
    AsyncGeneratorBodyInputs
);

/// Native callbacks are opaque callers. Only actual forwarding intrinsics
/// are transparent; changing a source binding or a public method cannot grant
/// another callable that intrinsic's identity. A JavaScript callee is never
/// opaque here: it installs its own source activation.
pub(super) fn emit_opaque_native_caller(
    callable: &GcLocal<FunctionObject>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let code = emit_callable_code(callable, schema, function);
    emit_native_code_i32(&code, schema, function);
    function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
    emit_opaque_native_code_i32(&code, schema, function);
    function.instruction(&Instruction::Else);
    function.instruction(&Instruction::I32Const(0));
    function.instruction(&Instruction::End);
    code.clear(function);
}

pub(super) fn emit_callable_code(
    callable: &GcLocal<FunctionObject>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcLocal<ExecutableCode> {
    schema.reserve_gc_local(function).initialize(
        schema
            .struct_type::<FunctionObject>()
            .field(FunctionObjectSchema::CODE)
            .read(callable, schema, function)
            .reference(),
        function,
    )
}

/// Whether the code is a native (standard or host) builtin rather than a
/// JavaScript source body.
pub(super) fn emit_native_code_i32(
    code: &GcLocal<ExecutableCode>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    schema
        .struct_type::<ExecutableCode>()
        .field(ExecutableCodeSchema::KIND)
        .read(code, schema, function);
    function.instruction(&Instruction::I32Const(
        crate::gc_types::ExecutableCodeKind::JavaScript.encode(),
    ));
    function.instruction(&Instruction::I32Ne);
}

/// For native code: whether it is not one of the forwarding intrinsics.
fn emit_opaque_native_code_i32(
    code: &GcLocal<ExecutableCode>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let builtin = schema.reserve_i32_local(function);
    schema
        .struct_type::<ExecutableCode>()
        .field(ExecutableCodeSchema::STANDARD_BUILTIN)
        .read(code, schema, function)
        .store(builtin, function);
    function.instruction(&Instruction::I32Const(1));
    for forwarding in FORWARDING_NATIVE_CALLERS {
        builtin.load(function);
        function.instruction(&Instruction::I32Const(forwarding.encode()));
        function.instruction(&Instruction::I32Ne);
        function.instruction(&Instruction::I32And);
    }
    schema.release_i32_local(builtin, function);
}

/// The caller half of a native invocation's legacy-caller barrier.
///
/// Only a native callee needs it. A JavaScript callee (ExecutableCodeKind::
/// JavaScript, exactly the planned User entries) installs its own source
/// activation, which saves the active source function at entry and restores
/// it on every body exit (`SourceActivation`); the proper-tail-call routes
/// already rely on that and reach such a callee with no boundary. A
/// caller-side save/restore around it would rewrite the value it already
/// holds, so it is emitted only for native code: an opaque native publishes
/// itself as the active function, and a forwarding intrinsic keeps the
/// caller's while its target runs.
pub(super) struct NativeCallerBoundary {
    native: crate::gc_types::I32Local,
    previous: GcLocal<FunctionObject, Nullable>,
}

impl NativeCallerBoundary {
    pub(super) fn enter(
        callable: &GcLocal<FunctionObject>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        let code = emit_callable_code(callable, schema, function);
        let boundary = Self::enter_with_code(callable, &code, true, schema, function);
        code.clear(function);
        boundary
    }

    pub(super) fn enter_published_local(
        callable: &GcLocal<FunctionObject>,
        code: &GcLocal<ExecutableCode>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        // The native local catalog excludes forwarding intrinsics.
        Self::enter_with_code(callable, code, false, schema, function)
    }

    fn enter_with_code(
        callable: &GcLocal<FunctionObject>,
        code: &GcLocal<ExecutableCode>,
        may_forward: bool,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        let previous = schema
            .reserve_gc_local::<FunctionObject, Nullable>(function)
            .initialize_null(schema, function);
        let native = schema.reserve_i32_local(function);
        emit_native_code_i32(code, schema, function);
        native.store(function);
        native.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        previous.replace(schema.load_active_source_function(function), function);
        if may_forward {
            emit_opaque_native_code_i32(code, schema, function);
            function.instruction(&Instruction::If(BlockType::Empty));
        }
        schema.replace_active_source_function(callable, function);
        if may_forward {
            function.instruction(&Instruction::End);
        }
        function.instruction(&Instruction::End);
        Self { native, previous }
    }

    pub(super) fn restore_in_place(&self, schema: &RuntimeSchema, function: &mut Function) {
        self.native.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        schema.replace_active_source_function(&self.previous, function);
        function.instruction(&Instruction::End);
    }

    pub(super) fn restore(self, schema: &RuntimeSchema, function: &mut Function) {
        self.restore_in_place(schema, function);
        schema.release_i32_local(self.native, function);
        self.previous.clear(function);
    }
}

impl RuntimeFunctionEntryDispatch {
    /// Called only after ValueLocals has provided a concrete FunctionObject.
    pub(crate) fn from_function(
        callable: &GcLocal<FunctionObject>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        let callable = schema
            .reserve_gc_local(function)
            .initialize(callable.load(schema, function), function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<FunctionObject>()
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        Self { callable, code }
    }

    pub(crate) fn release(self, function: &mut Function) {
        self.code.clear(function);
        self.callable.clear(function);
    }
}

macro_rules! runtime_family {
    ($method:ident, $entry:ident, $role:ident, $field:ident) => {
        impl RuntimeFunctionEntryDispatch {
            pub(crate) fn $method(
                &self,
                emitter: &mut FunctionBuilder<'_>,
                function: &mut Function,
                emit: impl FnOnce(
                    &$entry,
                    &mut FunctionBuilder<'_>,
                    &mut Function,
                ) -> Result<(), EmitError>,
            ) -> Result<(), EmitError> {
                let schema = emitter.runtime_schema();
                // The nullable code field is the branch predicate. A reference
                // becomes non-null only within the branch that proved it exists.
                // Each typed field read is a host lookup; read it exactly once.
                let optional = schema
                    .reserve_function_local::<$role, Nullable>(function)
                    .initialize(
                        schema
                            .struct_type::<ExecutableCode>()
                            .field(ExecutableCodeSchema::$field)
                            .read(&self.code, schema, function)
                            .callable(),
                        function,
                    );
                optional.load(function).is_null(function);
                function.instruction(&Instruction::I32Eqz);
                emitter.open_frame(ControlFrameKind::If, function);
                let code = schema
                    .reserve_function_local::<$role, _>(function)
                    .initialize(optional.load(function).require_non_null(function), function);
                let callable = schema
                    .reserve_gc_local(function)
                    .initialize(self.callable.load(schema, function), function);
                let entry = $entry { callable, code };
                emit(&entry, emitter, function)?;
                entry.clear(function);
                emitter.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                optional.clear(function);
                Ok(())
            }
        }
    };
}
runtime_family!(
    ordinary,
    RuntimeOrdinaryBodyEntry,
    OrdinaryCallable,
    ORDINARY_ENTRY
);
runtime_family!(
    generator,
    RuntimeGeneratorBodyEntry,
    GeneratorCallable,
    GENERATOR_ENTRY
);
runtime_family!(
    asynchronous,
    RuntimeAsyncBodyEntry,
    AsyncCallable,
    ASYNC_ENTRY
);
runtime_family!(
    async_generator,
    RuntimeAsyncGeneratorBodyEntry,
    AsyncGeneratorCallable,
    ASYNC_GENERATOR_ENTRY
);
