//! The single materialization of an actual callable's declared entry roles.

use super::*;
use crate::gc_types::{
    AsyncActivation, AsyncActivationSchema, AsyncGeneratorActivation,
    AsyncGeneratorActivationSchema, DirectEvalExecutionContext, Environment, EqRefLocal,
    FunctionContext, FunctionContextSchema, FunctionObject, FunctionObjectSchema, GcLocal,
    GeneratorActivation, GeneratorActivationSchema, I32Local, I64Local, InvocationFrame,
    InvocationFrameSchema, NonNullable, Nullable, PrivateEnvironment, ProgramInstance,
    ProgramInstanceLocals, RealmRecord, RuntimeSchema, StoredValue, ValueArray, ValueLocals,
};
use crate::runtime_helpers::RuntimeHelperFunctionBase;

struct CallableLocals {
    function: GcLocal<FunctionObject>,
    context: GcLocal<FunctionContext>,
}

enum EntryRoleLocals {
    Ordinary {
        callable: CallableLocals,
        caller_realm: GcLocal<RealmRecord>,
    },
    Generator {
        callable: CallableLocals,
        activation: GcLocal<GeneratorActivation>,
        frame: GcLocal<InvocationFrame>,
        resume_point: I32Local,
    },
    Async {
        callable: CallableLocals,
        activation: GcLocal<AsyncActivation>,
        frame: GcLocal<InvocationFrame>,
        resume_point: I32Local,
    },
    AsyncGenerator {
        callable: CallableLocals,
        activation: GcLocal<AsyncGeneratorActivation>,
        frame: GcLocal<InvocationFrame>,
        resume_point: I32Local,
    },
    PreparedScript {
        variable_environment: GcLocal<Environment, Nullable>,
        direct_eval_context: Option<GcLocal<DirectEvalExecutionContext, Nullable>>,
    },
}

pub(crate) enum ResumableEntryLocals<'a> {
    Generator(&'a GcLocal<GeneratorActivation>),
    Async(&'a GcLocal<AsyncActivation>),
    AsyncGenerator(&'a GcLocal<AsyncGeneratorActivation>),
}

/// Owned rooted copies of the declared parameters. A body keeps this owner;
/// callers borrow semantic roles rather than rematerializing physical locals.
enum BodyArguments {
    Vector {
        values: GcLocal<ValueArray>,
        count: I64Local,
    },
    Locals(Vec<EqRefLocal>),
    CountedLocals(CountedLocalArguments),
}

/// The actual count and original values of an invocation that observes them.
/// An adapter supplies the original vector; direct local calls omit it.
pub(crate) struct CountedLocalArguments {
    lanes: Vec<EqRefLocal>,
    count: I32Local,
    vector: GcLocal<ValueArray, Nullable>,
    owns_count: bool,
}

impl CountedLocalArguments {
    pub(crate) fn lanes(&self) -> &[EqRefLocal] {
        &self.lanes
    }

    pub(crate) fn count(&self) -> I32Local {
        self.count
    }

    pub(crate) fn vector(&self) -> &GcLocal<ValueArray, Nullable> {
        &self.vector
    }
}

/// Ordinary JS/native callables receive packed single-word `EqRef` values for
/// `this` and `new.target`; resumable bodies and prepared Scripts retain the
/// 3-lane `Value` representation.
enum EntryValueStorage {
    Packed(EqRefLocal),
    Unboxed(ValueLocals),
}

fn unpack_eqref_with_helper(
    source: &EqRefLocal,
    dest: &ValueLocals,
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
            .store(dest, f);
    } else {
        crate::gc_types::unpack_eqref_into_value(source, dest, schema, f);
    }
}

fn pack_value_with_helper(
    source: &ValueLocals,
    dest: &EqRefLocal,
    schema: &RuntimeSchema,
    helper_base: Option<RuntimeHelperFunctionBase>,
    f: &mut Function,
) {
    if let Some(base) = helper_base {
        crate::gc_types::pack_value_ref_fast_or_call(source, dest, schema, base, f);
    } else {
        crate::gc_types::pack_value_to_eqref(source, dest, schema, f);
    }
}

impl EntryValueStorage {
    fn copy_into_value(
        &self,
        dest: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        match self {
            Self::Unboxed(value) => dest.copy_from(value, f),
            Self::Packed(eq) => unpack_eqref_with_helper(eq, dest, schema, helper_base, f),
        }
    }

    fn copy_into_packed_eq(
        &self,
        dest: &EqRefLocal,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        match self {
            Self::Packed(eq) => dest.copy_from(eq, f),
            Self::Unboxed(value) => pack_value_with_helper(value, dest, schema, helper_base, f),
        }
    }

    fn as_eq(&self) -> Option<&EqRefLocal> {
        match self {
            Self::Packed(eq) => Some(eq),
            Self::Unboxed(_) => None,
        }
    }

    fn clear(self, f: &mut Function) {
        match self {
            Self::Packed(eq) => eq.release(f),
            Self::Unboxed(value) => value.clear(f),
        }
    }
}

#[derive(Clone, Copy)]
enum ArgumentLayout<'a> {
    Vector,
    Locals(&'a PlannedLocalArgumentsEntry),
}

pub(crate) struct BodyEntryLocals {
    role: EntryRoleLocals,
    program: ProgramInstanceLocals,
    this_value: EntryValueStorage,
    new_target: EntryValueStorage,
    arguments: BodyArguments,
    lexical_environment: GcLocal<Environment, Nullable>,
    private_environment: GcLocal<PrivateEnvironment, Nullable>,
}

fn callable_locals(schema: &RuntimeSchema, function: &mut Function) -> CallableLocals {
    let callable = schema.parameter_gc::<FunctionObject, NonNullable>(0, function);
    let context = schema.hold_gc_local(
        schema
            .struct_type::<FunctionObject>()
            .field(FunctionObjectSchema::CONTEXT)
            .read(&callable, schema, function)
            .reference(),
        function,
    );
    CallableLocals {
        function: callable,
        context,
    }
}

/// Null is an ABI encoding only for an empty vector. Take the module's shared
/// empty vector for it (a zero-length array has no index to write and no
/// consumer compares vector identity), then check the vector's length against the declared count once:
/// null with a nonzero count fails it like a short vector. The parameter
/// itself is never written, so a raw reader of it sees the argument.
fn normalize_arguments(
    schema: &RuntimeSchema,
    count_parameter: u32,
    vector_parameter: u32,
    function: &mut Function,
) -> (GcLocal<ValueArray>, I64Local) {
    let declared_count = schema.parameter_i64(count_parameter, function);
    let vector = schema.parameter_gc::<ValueArray, Nullable>(vector_parameter, function);
    let present = vector.non_null_or_else(schema, function, |function| {
        schema.empty_value_array(function)
    });
    let arguments = schema
        .reserve_gc_local(function)
        .initialize(present, function);
    vector.clear(function);
    let count = schema.reserve_i64_local(function);
    schema
        .array_type::<ValueArray>()
        .length(&arguments, schema, function);
    function.instruction(&Instruction::I64ExtendI32U);
    count.store(function);
    count.load(function);
    declared_count.load(function);
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);
    (arguments, count)
}

fn counted_narrow_arguments(
    formals: usize,
    schema: &RuntimeSchema,
    runtime_helper_base: Option<RuntimeHelperFunctionBase>,
    function: &mut Function,
) -> (BodyArguments, EqRefLocal) {
    let count = schema.reserve_i32_local(function);
    schema.parameter_i32(2, function).load(function);
    count.store(function);
    let vector = schema
        .reserve_gc_local(function)
        .initialize_null(schema, function);
    let new_target = schema.parameter_eqref(3, function);
    let lanes = (0..formals)
        .map(|index| schema.parameter_eqref(4 + index as u32, function))
        .collect::<Vec<_>>();
    count.load(function);
    function.instruction(&Instruction::I32Const(
        PlannedLocalArgumentsEntry::COUNTED_NARROW_VECTOR,
    ));
    function.instruction(&Instruction::I32Eq);
    function.unlikely(&Instruction::If(BlockType::Empty));
    function.rarely_reached();
    let actual_target = schema.parameter_eqref(4, function);
    new_target.copy_from(&actual_target, function);
    actual_target.release(function);
    vector.replace(schema.load_counted_narrow_vector(function), function);
    if let Some(base) = runtime_helper_base {
        assert!(lanes.len() <= 2, "narrow counted formals fit two lanes");
        schema
            .call_helper(
                crate::runtime_helpers::CountedNarrowUnpackArguments::new(&vector),
                base,
                function,
            )
            .store(count, lanes.first(), lanes.get(1), function);
    } else {
        vector.load(schema, function).is_null(function);
        function.instruction(&Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::Else);
        let array = schema.array_type::<ValueArray>();
        array.length(&vector, schema, function);
        function.instruction(&Instruction::End);
        count.store(function);
        for (index, lane) in lanes.iter().enumerate() {
            lane.set_undefined(schema, function);
            count.load(function);
            function.instruction(&Instruction::I32Const(index as i32));
            function.instruction(&Instruction::I32GtU);
            function.instruction(&Instruction::If(BlockType::Empty));
            let stored = schema.reserve_gc_local(function).initialize(
                array
                    .read(
                        &vector,
                        crate::gc_types::GcIndex::Constant(index as u32),
                        schema,
                        function,
                    )
                    .reference(),
                function,
            );
            crate::gc_types::pack_stored_value_to_eqref(&stored, lane, schema, function);
            stored.clear(function);
            function.instruction(&Instruction::End);
        }
    }
    function.instruction(&Instruction::End);
    (
        BodyArguments::CountedLocals(CountedLocalArguments {
            lanes,
            count,
            vector,
            owns_count: true,
        }),
        new_target,
    )
}

impl crate::emit::FunctionBuilder<'_> {
    /// Unpacks up to two narrow formal lanes from an adapter-supplied argument
    /// vector into packed `EqRef` values. Count validation against the full
    /// `i64` caller count runs in the vector adapter before the tail call.
    pub(crate) fn compile_counted_narrow_unpack_helper(
        &mut self,
    ) -> Result<Function, crate::EmitError> {
        use crate::runtime_helpers::{
            CountedNarrowUnpackParameters, HelperParameters, RuntimeHelperId,
        };
        let mut f = self.begin_helper_body(RuntimeHelperId::CountedNarrowUnpack);
        let p = self.helper_parameters::<CountedNarrowUnpackParameters>(&mut f);
        let s = self.runtime_schema();
        let count = s.reserve_i32_local(&mut f);
        let array = s.array_type::<ValueArray>();
        p.vector.load(s, &mut f).is_null(&mut f);
        f.instruction(&Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::Else);
        array.length(&p.vector, s, &mut f);
        f.instruction(&Instruction::End);
        count.store(&mut f);
        let first = s.reserve_eqref_local(&mut f);
        let second = s.reserve_eqref_local(&mut f);
        for (index, lane) in [(0u32, &first), (1u32, &second)] {
            lane.set_undefined(s, &mut f);
            count.load(&mut f);
            f.instruction(&Instruction::I32Const(index as i32));
            f.instruction(&Instruction::I32GtU);
            f.instruction(&Instruction::If(BlockType::Empty));
            let stored = s.reserve_gc_local(&mut f).initialize(
                array
                    .read(
                        &p.vector,
                        crate::gc_types::GcIndex::Constant(index),
                        s,
                        &mut f,
                    )
                    .reference(),
                &mut f,
            );
            self.emit_pack_stored_value_to_eqref(&stored, lane, &mut f);
            stored.clear(&mut f);
            f.instruction(&Instruction::End);
        }
        count.load(&mut f);
        first.load(&mut f);
        second.load(&mut f);
        second.release(&mut f);
        first.release(&mut f);
        s.release_i32_local(count, &mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}

fn frame_new_target(
    frame: &GcLocal<InvocationFrame>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> ValueLocals {
    let stored = schema.reserve_gc_local(function).initialize(
        schema
            .struct_type::<InvocationFrame>()
            .field(InvocationFrameSchema::NEW_TARGET)
            .read(frame, schema, function)
            .reference(),
        function,
    );
    let value = schema.reserve_value_local(function);
    schema
        .struct_type::<StoredValue>()
        .read_into(&stored, &value, schema, function);
    stored.clear(function);
    value
}

impl PlannedBodyEntry<'_> {
    pub(crate) fn materialize(
        &self,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> BodyEntryLocals {
        self.materialize_arguments(ArgumentLayout::Vector, schema, None, function)
    }

    pub(crate) fn materialize_local_arguments(
        &self,
        entry: &PlannedLocalArgumentsEntry,
        schema: &RuntimeSchema,
        runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) -> BodyEntryLocals {
        assert!(
            matches!(self, Self::Ordinary(_)),
            "local arguments require an ordinary body"
        );
        self.materialize_arguments(
            ArgumentLayout::Locals(entry),
            schema,
            runtime_helper_base,
            function,
        )
    }

    fn materialize_arguments(
        &self,
        arguments_layout: ArgumentLayout<'_>,
        schema: &RuntimeSchema,
        runtime_helper_base: Option<RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) -> BodyEntryLocals {
        let this_value = match self {
            Self::Ordinary(_) => EntryValueStorage::Packed(schema.parameter_eqref(1, function)),
            Self::Generator(_)
            | Self::Async(_)
            | Self::AsyncGenerator(_)
            | Self::PreparedScript(_) => {
                EntryValueStorage::Unboxed(schema.parameter_value(1, function))
            }
        };
        let role = match self {
            Self::Ordinary(_) => EntryRoleLocals::Ordinary {
                callable: callable_locals(schema, function),
                caller_realm: schema.parameter_gc::<RealmRecord, NonNullable>(
                    match arguments_layout {
                        ArgumentLayout::Vector => 5,
                        ArgumentLayout::Locals(entry) => entry.caller_realm_parameter(),
                    },
                    function,
                ),
            },
            Self::Generator(_) => {
                let callable = callable_locals(schema, function);
                let activation =
                    schema.parameter_gc::<GeneratorActivation, NonNullable>(4, function);
                let activation_type = schema.struct_type::<GeneratorActivation>();
                let frame = schema.reserve_gc_local(function).initialize(
                    activation_type
                        .field(GeneratorActivationSchema::FRAME)
                        .read(&activation, schema, function)
                        .reference(),
                    function,
                );
                let resume_point = schema.reserve_i32_local(function);
                activation_type
                    .field(GeneratorActivationSchema::RESUME_POINT)
                    .read(&activation, schema, function)
                    .store(resume_point, function);
                EntryRoleLocals::Generator {
                    callable,
                    activation,
                    frame,
                    resume_point,
                }
            }
            Self::Async(_) => {
                let callable = callable_locals(schema, function);
                let activation = schema.parameter_gc::<AsyncActivation, NonNullable>(4, function);
                let activation_type = schema.struct_type::<AsyncActivation>();
                let frame = schema.reserve_gc_local(function).initialize(
                    activation_type
                        .field(AsyncActivationSchema::FRAME)
                        .read(&activation, schema, function)
                        .reference(),
                    function,
                );
                let resume_point = schema.reserve_i32_local(function);
                activation_type
                    .field(AsyncActivationSchema::RESUME_POINT)
                    .read(&activation, schema, function)
                    .store(resume_point, function);
                EntryRoleLocals::Async {
                    callable,
                    activation,
                    frame,
                    resume_point,
                }
            }
            Self::AsyncGenerator(_) => {
                let callable = callable_locals(schema, function);
                let activation =
                    schema.parameter_gc::<AsyncGeneratorActivation, NonNullable>(4, function);
                let activation_type = schema.struct_type::<AsyncGeneratorActivation>();
                let frame = schema.reserve_gc_local(function).initialize(
                    activation_type
                        .field(AsyncGeneratorActivationSchema::FRAME)
                        .read(&activation, schema, function)
                        .reference(),
                    function,
                );
                let resume_point = schema.reserve_i32_local(function);
                activation_type
                    .field(AsyncGeneratorActivationSchema::RESUME_POINT)
                    .read(&activation, schema, function)
                    .store(resume_point, function);
                EntryRoleLocals::AsyncGenerator {
                    callable,
                    activation,
                    frame,
                    resume_point,
                }
            }
            Self::PreparedScript(entry) => EntryRoleLocals::PreparedScript {
                variable_environment: schema.parameter_gc(9, function),
                // The shared ABI has a nullable context parameter. Only direct
                // eval owns that role; global Scripts deliberately pass null.
                // Retain the planned kind so absence never becomes a required
                // direct-eval context during body initialization.
                direct_eval_context: match entry.1 {
                    PreparedScriptKind::DirectEval(_) => Some(schema.parameter_gc(11, function)),
                    PreparedScriptKind::IndirectEval
                    | PreparedScriptKind::RealmScript
                    | PreparedScriptKind::ShadowRealmEvaluate => None,
                },
            },
        };
        let program_index = match arguments_layout {
            ArgumentLayout::Vector => self.program_parameter_index(),
            ArgumentLayout::Locals(entry) => entry.program_parameter(),
        };
        // The native program context binds an initialized owner local,
        // never the caller's parameter (native_program_template): a copy.
        let program_parameter =
            schema.parameter_gc::<ProgramInstance, NonNullable>(program_index, function);
        let calling_program =
            ProgramInstanceLocals::bind(schema, program_parameter.load(schema, function), function);
        program_parameter.clear(function);
        let program = match &role {
            EntryRoleLocals::Ordinary { callable, .. }
            | EntryRoleLocals::Generator { callable, .. }
            | EntryRoleLocals::Async { callable, .. }
            | EntryRoleLocals::AsyncGenerator { callable, .. } => {
                let effective = ProgramInstanceLocals::for_function_entry(
                    schema,
                    &callable.context,
                    &calling_program,
                    function,
                );
                calling_program.clear(function);
                effective
            }
            EntryRoleLocals::PreparedScript { .. } => calling_program,
        };
        program.mark_native_context(schema, function);
        let (arguments, counted_new_target) = match arguments_layout {
            ArgumentLayout::Vector => {
                let (values, count) = match &role {
                    EntryRoleLocals::Ordinary { .. } => normalize_arguments(schema, 3, 4, function),
                    EntryRoleLocals::PreparedScript { .. } => {
                        normalize_arguments(schema, 7, 8, function)
                    }
                    EntryRoleLocals::Generator { .. }
                    | EntryRoleLocals::Async { .. }
                    | EntryRoleLocals::AsyncGenerator { .. } => {
                        normalize_arguments(schema, 5, 6, function)
                    }
                };
                (BodyArguments::Vector { values, count }, None)
            }
            ArgumentLayout::Locals(entry) if entry.counted_narrow_formals().is_some() => {
                let (arguments, new_target) = counted_narrow_arguments(
                    entry.counted_narrow_formals().expect("counted entry"),
                    schema,
                    runtime_helper_base,
                    function,
                );
                (arguments, Some(new_target))
            }
            ArgumentLayout::Locals(entry) => {
                let lanes = (0..entry.slot_count())
                    .map(|index| schema.parameter_eqref(3 + index as u32, function))
                    .collect();
                if entry.needs_argument_snapshot() {
                    let (count, vector) = entry
                        .arity()
                        .projection_parameters()
                        .expect("counted local entry has count and argv operands");
                    (
                        BodyArguments::CountedLocals(CountedLocalArguments {
                            lanes,
                            count: schema.parameter_i32(count, function),
                            vector: schema.parameter_gc(vector, function),
                            owns_count: false,
                        }),
                        None,
                    )
                } else {
                    (BodyArguments::Locals(lanes), None)
                }
            }
        };
        let new_target = counted_new_target
            .map(EntryValueStorage::Packed)
            .unwrap_or_else(|| match &role {
                EntryRoleLocals::Ordinary { .. } => {
                    EntryValueStorage::Packed(schema.parameter_eqref(2, function))
                }
                EntryRoleLocals::PreparedScript { .. } => {
                    EntryValueStorage::Unboxed(schema.parameter_value(4, function))
                }
                EntryRoleLocals::Generator { frame, .. }
                | EntryRoleLocals::Async { frame, .. }
                | EntryRoleLocals::AsyncGenerator { frame, .. } => {
                    EntryValueStorage::Unboxed(frame_new_target(frame, schema, function))
                }
            });
        let lexical_environment = match &role {
            EntryRoleLocals::Ordinary { callable, .. } => {
                schema.reserve_gc_local(function).initialize(
                    schema
                        .struct_type::<FunctionContext>()
                        .field(FunctionContextSchema::LEXICAL_ENVIRONMENT)
                        .read(&callable.context, schema, function)
                        .reference(),
                    function,
                )
            }
            EntryRoleLocals::Generator { frame, .. }
            | EntryRoleLocals::Async { frame, .. }
            | EntryRoleLocals::AsyncGenerator { frame, .. } => {
                schema.reserve_gc_local(function).initialize(
                    schema
                        .struct_type::<InvocationFrame>()
                        .field(InvocationFrameSchema::LEXICAL_ENVIRONMENT)
                        .read(frame, schema, function)
                        .reference(),
                    function,
                )
            }
            EntryRoleLocals::PreparedScript { .. } => schema.parameter_gc(0, function),
        };
        let private_environment = match &role {
            EntryRoleLocals::Ordinary { callable, .. }
            | EntryRoleLocals::Generator { callable, .. }
            | EntryRoleLocals::Async { callable, .. }
            | EntryRoleLocals::AsyncGenerator { callable, .. } => {
                schema.reserve_gc_local(function).initialize(
                    schema
                        .struct_type::<FunctionContext>()
                        .field(FunctionContextSchema::PRIVATE_ENVIRONMENT)
                        .read(&callable.context, schema, function)
                        .reference(),
                    function,
                )
            }
            EntryRoleLocals::PreparedScript { .. } => schema.parameter_gc(10, function),
        };
        BodyEntryLocals {
            role,
            program,
            this_value,
            new_target,
            arguments,
            lexical_environment,
            private_environment,
        }
    }
}

impl BodyEntryLocals {
    pub(crate) fn program(&self) -> &ProgramInstanceLocals {
        &self.program
    }
    pub(crate) fn caller_realm(&self) -> Option<&GcLocal<RealmRecord>> {
        match &self.role {
            EntryRoleLocals::Ordinary { caller_realm, .. } => Some(caller_realm),
            EntryRoleLocals::Generator { .. }
            | EntryRoleLocals::Async { .. }
            | EntryRoleLocals::AsyncGenerator { .. }
            | EntryRoleLocals::PreparedScript { .. } => None,
        }
    }
    pub(crate) fn copy_this_value_into_value(
        &self,
        dest: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        self.this_value
            .copy_into_value(dest, schema, helper_base, f);
    }
    pub(crate) fn copy_this_value_into_packed_eq(
        &self,
        dest: &EqRefLocal,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        self.this_value
            .copy_into_packed_eq(dest, schema, helper_base, f);
    }
    pub(crate) fn copy_new_target_into_value(
        &self,
        dest: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        self.new_target
            .copy_into_value(dest, schema, helper_base, f);
    }
    pub(crate) fn copy_new_target_into_packed_eq(
        &self,
        dest: &EqRefLocal,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) {
        self.new_target
            .copy_into_packed_eq(dest, schema, helper_base, f);
    }
    pub(crate) fn this_value_eq(&self) -> Option<&EqRefLocal> {
        self.this_value.as_eq()
    }
    pub(crate) fn new_target_eq(&self) -> Option<&EqRefLocal> {
        self.new_target.as_eq()
    }
    pub(crate) fn arguments(&self) -> &GcLocal<ValueArray> {
        match &self.arguments {
            BodyArguments::Vector { values, .. } => values,
            BodyArguments::Locals(_) | BodyArguments::CountedLocals(_) => {
                unreachable!("validated local-arguments body cannot observe its vector")
            }
        }
    }
    pub(crate) fn argument_count(&self) -> I64Local {
        match &self.arguments {
            BodyArguments::Vector { count, .. } => *count,
            BodyArguments::Locals(_) | BodyArguments::CountedLocals(_) => {
                unreachable!("local arguments do not have a vector ABI count")
            }
        }
    }

    pub(crate) fn counted_local_arguments(&self) -> Option<&CountedLocalArguments> {
        match &self.arguments {
            BodyArguments::CountedLocals(arguments) => Some(arguments),
            _ => None,
        }
    }

    /// Entry values remain immutable roots while parameter bindings are assigned.
    /// Missing incoming arguments were padded by the caller or vector adapter.
    pub(crate) fn copy_local_argument(
        &self,
        index: usize,
        destination: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) -> bool {
        let values = match &self.arguments {
            BodyArguments::Vector { .. } => return false,
            BodyArguments::Locals(lanes) => lanes,
            BodyArguments::CountedLocals(arguments) => &arguments.lanes,
        };
        let value = values
            .get(index)
            .expect("validated local-argument formal has a declared slot");
        unpack_eqref_with_helper(value, destination, schema, helper_base, function);
        true
    }

    /// Copies a packed local-argument lane directly with zero unpack/repack.
    pub(crate) fn copy_local_argument_into_packed_eq(
        &self,
        index: usize,
        destination: &EqRefLocal,
        function: &mut Function,
    ) -> bool {
        let values = match &self.arguments {
            BodyArguments::Vector { .. } => return false,
            BodyArguments::Locals(lanes) => lanes,
            BodyArguments::CountedLocals(arguments) => &arguments.lanes,
        };
        let value = values
            .get(index)
            .expect("validated local-argument formal has a declared slot");
        destination.copy_from(value, function);
        true
    }
    pub(crate) fn lexical_environment(&self) -> &GcLocal<Environment, Nullable> {
        &self.lexical_environment
    }
    pub(crate) fn private_environment(&self) -> &GcLocal<PrivateEnvironment, Nullable> {
        &self.private_environment
    }
    fn callable(&self) -> Option<&CallableLocals> {
        match &self.role {
            EntryRoleLocals::Ordinary {
                callable: value, ..
            }
            | EntryRoleLocals::Generator {
                callable: value, ..
            }
            | EntryRoleLocals::Async {
                callable: value, ..
            }
            | EntryRoleLocals::AsyncGenerator {
                callable: value, ..
            } => Some(value),
            EntryRoleLocals::PreparedScript { .. } => None,
        }
    }
    pub(crate) fn function_object(&self) -> Option<&GcLocal<FunctionObject>> {
        self.callable().map(|callable| &callable.function)
    }
    pub(crate) fn function_context(&self) -> Option<&GcLocal<FunctionContext>> {
        self.callable().map(|callable| &callable.context)
    }
    pub(crate) fn resume_frame(&self) -> Option<&GcLocal<InvocationFrame>> {
        match &self.role {
            EntryRoleLocals::Generator { frame, .. }
            | EntryRoleLocals::Async { frame, .. }
            | EntryRoleLocals::AsyncGenerator { frame, .. } => Some(frame),
            EntryRoleLocals::Ordinary { .. } | EntryRoleLocals::PreparedScript { .. } => None,
        }
    }
    pub(crate) fn resume_point(&self) -> Option<I32Local> {
        match &self.role {
            EntryRoleLocals::Generator { resume_point, .. }
            | EntryRoleLocals::Async { resume_point, .. }
            | EntryRoleLocals::AsyncGenerator { resume_point, .. } => Some(*resume_point),
            EntryRoleLocals::Ordinary { .. } | EntryRoleLocals::PreparedScript { .. } => None,
        }
    }
    pub(crate) fn resume_activation(&self) -> Option<ResumableEntryLocals<'_>> {
        match &self.role {
            EntryRoleLocals::Generator { activation, .. } => {
                Some(ResumableEntryLocals::Generator(activation))
            }
            EntryRoleLocals::Async { activation, .. } => {
                Some(ResumableEntryLocals::Async(activation))
            }
            EntryRoleLocals::AsyncGenerator { activation, .. } => {
                Some(ResumableEntryLocals::AsyncGenerator(activation))
            }
            EntryRoleLocals::Ordinary { .. } | EntryRoleLocals::PreparedScript { .. } => None,
        }
    }
    pub(crate) fn variable_environment(&self) -> Option<&GcLocal<Environment, Nullable>> {
        match &self.role {
            EntryRoleLocals::PreparedScript {
                variable_environment,
                ..
            } => Some(variable_environment),
            EntryRoleLocals::Ordinary { .. }
            | EntryRoleLocals::Generator { .. }
            | EntryRoleLocals::Async { .. }
            | EntryRoleLocals::AsyncGenerator { .. } => None,
        }
    }
    pub(crate) fn direct_eval_context(
        &self,
    ) -> Option<&GcLocal<DirectEvalExecutionContext, Nullable>> {
        match &self.role {
            EntryRoleLocals::PreparedScript {
                direct_eval_context,
                ..
            } => direct_eval_context.as_ref(),
            EntryRoleLocals::Ordinary { .. }
            | EntryRoleLocals::Generator { .. }
            | EntryRoleLocals::Async { .. }
            | EntryRoleLocals::AsyncGenerator { .. } => None,
        }
    }
    pub(crate) fn clear(self, schema: &RuntimeSchema, function: &mut Function) {
        self.private_environment.clear(function);
        self.lexical_environment.clear(function);
        match self.arguments {
            BodyArguments::Vector { values, count } => {
                schema.release_i64_local(count, function);
                values.clear(function);
            }
            BodyArguments::Locals(values) => {
                for value in values {
                    value.release(function);
                }
            }
            BodyArguments::CountedLocals(arguments) => {
                if arguments.owns_count {
                    schema.release_i32_local(arguments.count, function);
                }
                arguments.vector.clear(function);
                for lane in arguments.lanes {
                    lane.release(function);
                }
            }
        }
        self.new_target.clear(function);
        self.this_value.clear(function);
        match self.role {
            EntryRoleLocals::Ordinary {
                callable,
                caller_realm,
            } => {
                caller_realm.clear(function);
                callable.clear(function);
            }
            EntryRoleLocals::Generator {
                callable,
                activation,
                frame,
                resume_point,
            } => {
                schema.release_i32_local(resume_point, function);
                frame.clear(function);
                activation.clear(function);
                callable.clear(function);
            }
            EntryRoleLocals::Async {
                callable,
                activation,
                frame,
                resume_point,
            } => {
                schema.release_i32_local(resume_point, function);
                frame.clear(function);
                activation.clear(function);
                callable.clear(function);
            }
            EntryRoleLocals::AsyncGenerator {
                callable,
                activation,
                frame,
                resume_point,
            } => {
                schema.release_i32_local(resume_point, function);
                frame.clear(function);
                activation.clear(function);
                callable.clear(function);
            }
            EntryRoleLocals::PreparedScript {
                variable_environment,
                direct_eval_context,
            } => {
                if let Some(context) = direct_eval_context {
                    context.clear(function);
                }
                variable_environment.clear(function);
            }
        }
        self.program.clear(function);
    }
}

impl CallableLocals {
    fn clear(self, function: &mut Function) {
        self.context.clear(function);
        self.function.clear(function);
    }
}
