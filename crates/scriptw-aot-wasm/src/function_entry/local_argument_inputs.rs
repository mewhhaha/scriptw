//! Published local entries consume borrowed rooted value triples without an argv.
use super::runtime_dispatch::{emit_callable_code, emit_native_code_i32, NativeCallerBoundary};
use super::*;
use crate::gc_types::{
    CountedNarrowCallable, ExecutableCode, ExecutableCodeSchema, ExtendedLocalArgumentsCallable,
    FunctionLocal, FunctionObject, GcCallResult, GcEntryFunctionRole, GcLocal, GcNullability,
    LocalArgumentsCallable, Nullable, ProgramInstanceLocals, RealmRecord, RuntimeSchema,
    ValueArray, ValueLocals, WideLocalArgumentsCallable,
};

/// Each typed role owns the matching physical entry field and argument extent.
pub(crate) trait LocalArgumentsCallableRole: GcEntryFunctionRole + Sized {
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

/// Local callers pass the actual values only. Missing lanes are padded while
/// the wide ABI carries the original count and marks the vector as absent.
pub(crate) struct LocalArgumentCallInputs<'a, R: LocalArgumentsCallableRole> {
    receiver: &'a ValueLocals,
    new_target: Option<&'a ValueLocals>,
    arguments: &'a [&'a ValueLocals],
    caller_realm: &'a GcLocal<RealmRecord>,
    calling_program: &'a ProgramInstanceLocals,
    role: std::marker::PhantomData<R>,
}

impl<'a, R: LocalArgumentsCallableRole> LocalArgumentCallInputs<'a, R> {
    pub(crate) fn call(
        receiver: &'a ValueLocals,
        arguments: &'a [&'a ValueLocals],
        caller_realm: &'a GcLocal<RealmRecord>,
        calling_program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(
            arguments.len() <= R::ARITY.slot_count(),
            "typed argument extent validated before emission"
        );
        Self {
            receiver,
            new_target: None,
            arguments,
            caller_realm,
            calling_program,
            role: std::marker::PhantomData,
        }
    }

    pub(crate) fn construct(
        receiver: &'a ValueLocals,
        new_target: &'a ValueLocals,
        arguments: &'a [&'a ValueLocals],
        caller_realm: &'a GcLocal<RealmRecord>,
        calling_program: &'a ProgramInstanceLocals,
    ) -> Self {
        assert!(!R::COUNTED_NARROW, "counted narrow construction keeps argv");
        let mut inputs = Self::call(receiver, arguments, caller_realm, calling_program);
        inputs.new_target = Some(new_target);
        inputs
    }

    pub(crate) fn emit_call(
        &self,
        callable: &GcLocal<FunctionObject>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcCallResult {
        let code = emit_callable_code(callable, schema, function);
        let completion = self.emit_call_with_code(callable, &code, entry, schema, function);
        code.clear(function);
        completion
    }

    pub(crate) fn emit_call_with_code(
        &self,
        callable: &GcLocal<FunctionObject>,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcCallResult {
        let boundary = (!R::COUNTED_NARROW)
            .then(|| NativeCallerBoundary::enter_published_local(callable, code, schema, function));
        self.emit(callable, schema, function);
        let result = schema.call_reference(entry, function);
        if let Some(boundary) = boundary {
            boundary.restore(schema, function);
        }
        result
    }

    pub(crate) fn emit_return_call(
        &self,
        callable: &GcLocal<FunctionObject>,
        code: &GcLocal<ExecutableCode>,
        entry: &FunctionLocal<R>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        if !R::COUNTED_NARROW {
            // Every native typed-local entry is opaque. Source entries own their
            // activations and can still be entered via a proper tail call.
            emit_native_code_i32(code, schema, function);
            function.instruction(&Instruction::If(BlockType::Empty));
            let previous = schema
                .reserve_gc_local(function)
                .initialize(schema.load_active_source_function(function), function);
            schema.replace_active_source_function(callable, function);
            self.emit(callable, schema, function);
            let completion = schema.reserve_completion(function);
            completion.store_call(schema.call_reference(entry, function), function);
            schema.replace_active_source_function(&previous, function);
            previous.clear(function);
            completion.emit(function);
            completion.clear(function);
            function.instruction(&Instruction::Return);
            function.instruction(&Instruction::End);
        }
        self.emit(callable, schema, function);
        entry.load(function);
        function.instruction(&Instruction::ReturnCallRef(R::SIGNATURE.type_index()));
    }

    pub(crate) fn emit_planned_call(
        &self,
        callable: &GcLocal<FunctionObject>,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcCallResult {
        assert_eq!(
            entry.arity(),
            R::ARITY,
            "direct local entry has the validated argument extent"
        );
        assert_eq!(entry.counted_narrow_formals().is_some(), R::COUNTED_NARROW);
        self.emit(callable, schema, function);
        schema.call_local_arguments_entry(entry, function)
    }

    pub(crate) fn emit_planned_return_call(
        &self,
        callable: &GcLocal<FunctionObject>,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        assert_eq!(
            entry.arity(),
            R::ARITY,
            "direct local tail entry has the validated argument extent"
        );
        assert_eq!(entry.counted_narrow_formals().is_some(), R::COUNTED_NARROW);
        self.emit(callable, schema, function);
        entry.emit_return_call_instruction(function);
    }

    fn emit(
        &self,
        callable: &GcLocal<FunctionObject>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        callable.load(schema, function);
        self.receiver.emit(function);
        if R::COUNTED_NARROW {
            function.instruction(&Instruction::I32Const(self.arguments.len() as i32));
            function.instruction(&Instruction::I64Const(0));
            function.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Abstract {
                shared: false,
                ty: wasm_encoder::AbstractHeapType::Eq,
            }));
        } else {
            match self.new_target {
                Some(new_target) => new_target.emit(function),
                None => emit_undefined_argument(function),
            }
        }
        for argument in self.arguments {
            argument.emit(function);
        }
        for _ in self.arguments.len()..R::ARITY.slot_count() {
            emit_undefined_argument(function);
        }
        if R::ARITY.projection_parameters().is_some() {
            function.instruction(&Instruction::I32Const(self.arguments.len() as i32));
            function.instruction(&Instruction::RefNull(
                schema
                    .reference_type::<ValueArray>(GcNullability::Nullable)
                    .heap_type,
            ));
        }
        self.caller_realm.load(schema, function);
        self.calling_program.reference(schema, function);
    }
}

fn emit_undefined_argument(function: &mut Function) {
    function.instruction(&Instruction::I32Const(ValueKind::Undefined.tag() as i32));
    function.instruction(&Instruction::I64Const(0));
    function.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Abstract {
        shared: false,
        ty: wasm_encoder::AbstractHeapType::Eq,
    }));
}
