use super::*;
use crate::function_entry::{LocalArgumentCallInputs, LocalArgumentsCallableRole};

impl FunctionBuilder<'_> {
    /// Attest the actual retained closure before any request is admitted.
    /// Callable context, executable code and the typed entry are immutable.
    pub(crate) fn compile_embedding_http_request_admission(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::EmbeddingHttpRequestAdmission);
        let parameters =
            self.helper_parameters::<EmbeddingHttpRequestAdmissionParameters>(&mut function);
        let schema = self.runtime_schema();
        let admitted = schema.reserve_i32_local(&mut function);
        admitted.set_constant(0, &mut function);
        let rejected = self.open_frame(ControlFrameKind::Block, &mut function);
        let callable = self.emit_local_argument_callable_or_branch(
            &parameters.callee,
            rejected,
            &mut function,
        );
        let context = schema.reserve_gc_local(&mut function).initialize(
            schema
                .field(FunctionObjectSchema::CONTEXT)
                .read(&callable, schema, &mut function)
                .reference(),
            &mut function,
        );
        let code = schema.reserve_gc_local(&mut function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, &mut function)
                .reference(),
            &mut function,
        );
        // Defining realm and program must be the same ones the ordinary
        // host call would supply as its caller context.
        schema
            .field(FunctionContextSchema::REALM)
            .read(&context, schema, &mut function)
            .reference();
        parameters.entry_realm.load(schema, &mut function);
        function.instruction(&Instruction::RefEq);
        schema
            .field(FunctionContextSchema::DEFINING_PROGRAM)
            .read(&context, schema, &mut function)
            .reference();
        parameters.entry_program.load(schema, &mut function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32And);
        let entry =
            ExtendedLocalArgumentsCallable::load_optional_entry(&code, schema, &mut function);
        entry.load(&mut function).is_null(&mut function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        admitted.store(&mut function);
        entry.clear(&mut function);
        code.clear(&mut function);
        context.clear(&mut function);
        callable.clear(&mut function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        admitted.load(&mut function);
        schema.release_i32_local(admitted, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// The admitted body expects twelve ordinary JS arguments. This host
    /// signature fits the host's small typed-call ABI without an argv.
    pub(crate) fn compile_embedding_http_request(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::EmbeddingHttpRequest);
        let parameters = self.helper_parameters::<EmbeddingHttpRequestParameters>(&mut function);
        let schema = self.runtime_schema();
        let context = schema.reserve_gc_local(&mut function).initialize(
            schema
                .field(FunctionObjectSchema::CONTEXT)
                .read(&parameters.callee, schema, &mut function)
                .reference(),
            &mut function,
        );
        let realm = schema.reserve_gc_local(&mut function).initialize(
            schema
                .field(FunctionContextSchema::REALM)
                .read(&context, schema, &mut function)
                .reference(),
            &mut function,
        );
        let program = ProgramInstanceLocals::bind(
            schema,
            schema
                .field(FunctionContextSchema::DEFINING_PROGRAM)
                .read(&context, schema, &mut function)
                .reference()
                .require_non_null(&mut function),
            &mut function,
        );
        self.bind_entry_program(program, &mut function);
        self.replace_current_realm(&realm, &mut function);
        self.replace_current_environment(
            schema
                .field(RealmRecordSchema::GLOBAL_ENVIRONMENT)
                .read(&realm, schema, &mut function)
                .reference(),
            &mut function,
        );

        let code = schema.reserve_gc_local(&mut function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&parameters.callee, schema, &mut function)
                .reference(),
            &mut function,
        );
        let optional_entry =
            ExtendedLocalArgumentsCallable::load_optional_entry(&code, schema, &mut function);
        let entry = schema.reserve_function_local(&mut function).initialize(
            optional_entry
                .load(&mut function)
                .require_non_null(&mut function),
            &mut function,
        );
        optional_entry.clear(&mut function);
        context.clear(&mut function);

        let arguments: [EqRefLocal; 12] =
            std::array::from_fn(|_| schema.reserve_eqref_local(&mut function));
        arguments[0].set_reference(&parameters.request_id, schema, &mut function);
        unpack_u32_pair(
            parameters.handles,
            &arguments[1],
            &arguments[2],
            schema,
            &mut function,
        );
        emit_u32_argument(&arguments[3], schema, &mut function, |function| {
            parameters.options.load(function);
            function.instruction(&Instruction::I32Const(3));
            function.instruction(&Instruction::I32ShrU);
        });
        unpack_u32_pair(
            parameters.limits,
            &arguments[4],
            &arguments[5],
            schema,
            &mut function,
        );
        self.emit_pack_number_bits_to_eqref(parameters.now_bits, &arguments[6], &mut function);
        self.emit_pack_number_bits_to_eqref(parameters.perf_bits, &arguments[7], &mut function);
        emit_u32_argument(&arguments[8], schema, &mut function, |function| {
            parameters.options.load(function);
            function.instruction(&Instruction::I32Const(7));
            function.instruction(&Instruction::I32And);
        });
        arguments[9].set_reference(&parameters.url, schema, &mut function);
        set_nullable_string(
            &arguments[10],
            &parameters.input_request_id,
            schema,
            &mut function,
        );
        set_nullable_string(&arguments[11], &parameters.headers, schema, &mut function);

        let receiver = schema.reserve_eqref_local(&mut function);
        receiver.set_undefined(schema, &mut function);
        let values = arguments.each_ref();
        let inputs = LocalArgumentCallInputs::<ExtendedLocalArgumentsCallable>::call(
            &parameters.callee,
            &receiver,
            &values,
            &realm,
            self.current_program(),
        );
        let helper_base = self.runtime_helper_base()?;
        function.instruction(&Instruction::Block(BlockType::Empty));
        let unwind_done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        function.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
        ));
        inputs.call_published_with_code_catching(
            &code,
            &entry,
            schema,
            Some(helper_base),
            self.completion(),
            &mut function,
        );
        function.instruction(&Instruction::End);
        function.branch_to_label(unwind_done);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.replace_current_realm(&realm, &mut function);
        function.instruction(&Instruction::ThrowRef);
        function.instruction(&Instruction::End);
        // A proper tail call can leave a different realm active.
        self.replace_current_realm(&realm, &mut function);
        self.completion().normalize_call(&mut function);
        self.emit_embedding_adopt_result(&mut function);
        self.emit_embedding_drain(&mut function)?;
        self.completion().emit(&mut function);

        receiver.release(&mut function);
        for argument in arguments.into_iter().rev() {
            argument.release(&mut function);
        }
        entry.clear(&mut function);
        code.clear(&mut function);
        realm.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}

fn unpack_u32_pair(
    bits: I64Local,
    low: &EqRefLocal,
    high: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    emit_u32_argument(low, schema, function, |function| {
        bits.load(function);
        function.instruction(&Instruction::I32WrapI64);
    });
    emit_u32_argument(high, schema, function, |function| {
        bits.load(function);
        function.instruction(&Instruction::I64Const(32));
        function.instruction(&Instruction::I64ShrU);
        function.instruction(&Instruction::I32WrapI64);
    });
}

fn emit_u32_argument(
    value: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
    emit: impl FnOnce(&mut Function),
) {
    let raw = schema.reserve_i32_local(function);
    emit(function);
    raw.store(function);
    raw.load(function);
    function.instruction(&Instruction::I32Const(1 << 30));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::If(BlockType::Empty));
    raw.load(function);
    function.instruction(&Instruction::RefI31);
    value.store(function);
    function.instruction(&Instruction::Else);
    let bits = schema.reserve_i64_local(function);
    raw.load(function);
    function.instruction(&Instruction::F64ConvertI32U);
    function.instruction(&Instruction::I64ReinterpretF64);
    bits.store(function);
    let _ = schema
        .struct_type::<BoxedNumber>()
        .construct((GcOperand::i64_local(bits),), function);
    value.store(function);
    schema.release_i64_local(bits, function);
    function.instruction(&Instruction::End);
    schema.release_i32_local(raw, function);
}

fn set_nullable_string(
    value: &EqRefLocal,
    string: &GcLocal<StringValue, Nullable>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    string.load(schema, function).is_null(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    let _ = schema.packed_null(function);
    value.store(function);
    function.instruction(&Instruction::Else);
    string.load(schema, function);
    value.store(function);
    function.instruction(&Instruction::End);
}
