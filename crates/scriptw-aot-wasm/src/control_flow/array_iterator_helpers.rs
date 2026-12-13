//! Shared kernels retain the actual iterator record and caller authority.

use super::*;
use crate::runtime_helpers::{
    ArrayAccumulationStepValueArguments, ArrayAccumulationStepValueParameters,
    ArrayIteratorCloseArguments, ArrayIteratorCloseParameters, ArrayIteratorElisionArguments,
    ArrayIteratorElisionParameters, ArrayIteratorStepValueArguments,
    ArrayIteratorStepValueParameters, ForOfAbruptCloseParameters, ForOfIteratorAcquireArguments,
    ForOfIteratorAcquireParameters, ForOfIteratorStepArguments, ForOfIteratorStepParameters,
    HelperParameters,
};

impl FunctionBuilder<'_> {
    pub(crate) fn emit_sync_iterator_close(
        &mut self,
        iterator: &OwnedSyncIterator,
        pending: &CompletionLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if matches!(iterator.consumer, SyncIteratorConsumer::ArrayDestructuring) {
            return self.emit_array_iterator_close_call(iterator, pending, result, function);
        }
        self.emit_sync_iterator_close_inline(iterator, pending, result, function)
    }

    pub(super) fn emit_sync_iterator_step_into(
        &mut self,
        iterator: &OwnedSyncIterator,
        done: I32Local,
        value: Option<&ValueLocals>,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if matches!(iterator.consumer, SyncIteratorConsumer::ArrayDestructuring) {
            return self.emit_array_iterator_step_call(iterator, done, value, result, function);
        }
        if matches!(iterator.consumer, SyncIteratorConsumer::ArrayAccumulation) {
            if let Some(value) = value {
                return self
                    .emit_array_accumulation_step_call(iterator, done, value, result, function);
            }
        }
        if let (SyncIteratorConsumer::ForOf, Some(value)) = (iterator.consumer, value) {
            let schema = self.runtime_schema();
            let realm = self.emit_execution_realm(function);
            schema
                .call_helper(
                    ForOfIteratorStepArguments::new(
                        iterator.record(),
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    self.runtime_helper_base()?,
                    function,
                )
                .store(result, function);
            realm.clear(function);
            self.finish_array_iterator_step_call(iterator, done, Some(value), result, function);
            return Ok(());
        }
        self.emit_sync_iterator_step_inline_into(iterator, done, value, result, function)
    }

    pub(super) fn emit_array_iterator_step_call(
        &mut self,
        iterator: &OwnedSyncIterator,
        done: I32Local,
        value: Option<&ValueLocals>,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        // Preserve the inline kernel's error-Realm resolution before the call.
        let realm = self.emit_execution_realm(function);
        let base = self.runtime_helper_base()?;
        match value {
            Some(_) => schema.call_helper(
                ArrayIteratorStepValueArguments::new(
                    iterator.record(),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                base,
                function,
            ),
            None => schema.call_helper(
                ArrayIteratorElisionArguments::new(
                    iterator.record(),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                base,
                function,
            ),
        }
        .store(result, function);
        realm.clear(function);
        self.finish_array_iterator_step_call(iterator, done, value, result, function);
        Ok(())
    }

    fn emit_array_accumulation_step_call(
        &mut self,
        iterator: &OwnedSyncIterator,
        done: I32Local,
        value: &ValueLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let realm = self.emit_execution_realm(function);
        schema
            .call_helper(
                ArrayAccumulationStepValueArguments::new(
                    iterator.record(),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(result, function);
        realm.clear(function);
        self.finish_array_iterator_step_call(iterator, done, Some(value), result, function);
        Ok(())
    }

    fn finish_array_iterator_step_call(
        &mut self,
        iterator: &OwnedSyncIterator,
        done: I32Local,
        value: Option<&ValueLocals>,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema
            .struct_type::<IteratorRecord>()
            .field(IteratorRecordSchema::DONE)
            .read(iterator.record(), schema, function)
            .store(done, function);
        if let Some(value) = value {
            // A normal exhausted step can return its original `done` property
            // value. Leave the caller's output unchanged in that case.
            done.load(function);
            function.instruction(&Instruction::I32Eqz);
            result.kind().load(function);
            function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
            function.instruction(&Instruction::I32Eq);
            function.instruction(&Instruction::I32And);
            self.open_frame(ControlFrameKind::If, function);
            value.copy_from(result.value(), function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        // `_into` callers finalize retained state before propagating Throw.
    }

    pub(super) fn emit_array_iterator_close_call(
        &mut self,
        iterator: &OwnedSyncIterator,
        pending: &CompletionLocals,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let realm = self.emit_execution_realm(function);
        schema
            .call_helper(
                ArrayIteratorCloseArguments::new(
                    iterator.record(),
                    pending,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(result, function);
        realm.clear(function);
        Ok(())
    }

    fn own_array_iterator_parameter(
        &self,
        record: &GcLocal<IteratorRecord>,
        consumer: SyncIteratorConsumer,
        function: &mut Function,
    ) -> OwnedSyncIterator {
        let schema = self.runtime_schema();
        OwnedSyncIterator {
            record: schema
                .reserve_gc_local(function)
                .initialize(record.load(schema, function), function),
            consumer,
        }
    }

    pub(crate) fn compile_array_iterator_step_value_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ArrayIteratorStepValue);
        let parameters = self.helper_parameters::<ArrayIteratorStepValueParameters>(&mut function);
        self.emit_iterator_step_value_helper_result(
            &parameters.iterator,
            SyncIteratorConsumer::ArrayDestructuring,
            &mut function,
        )?;
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn compile_array_iterator_elision_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ArrayIteratorElision);
        let parameters = self.helper_parameters::<ArrayIteratorElisionParameters>(&mut function);
        let schema = self.runtime_schema();
        let iterator = self.own_array_iterator_parameter(
            &parameters.iterator,
            SyncIteratorConsumer::ArrayDestructuring,
            &mut function,
        );
        let done = schema.reserve_i32_local(&mut function);
        let result = schema.reserve_completion(&mut function);
        self.emit_sync_iterator_step_inline_into(&iterator, done, None, &result, &mut function)?;
        result.emit(&mut function);
        result.clear(&mut function);
        schema.release_i32_local(done, &mut function);
        iterator.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn compile_array_iterator_close_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ArrayIteratorClose);
        let parameters = self.helper_parameters::<ArrayIteratorCloseParameters>(&mut function);
        let schema = self.runtime_schema();
        let iterator = self.own_array_iterator_parameter(
            &parameters.iterator,
            SyncIteratorConsumer::ArrayDestructuring,
            &mut function,
        );
        let result = schema.reserve_completion(&mut function);
        self.emit_sync_iterator_close_inline(
            &iterator,
            &parameters.pending,
            &result,
            &mut function,
        )?;
        result.emit(&mut function);
        result.clear(&mut function);
        iterator.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn compile_array_accumulation_step_value_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ArrayAccumulationStepValue);
        let parameters =
            self.helper_parameters::<ArrayAccumulationStepValueParameters>(&mut function);
        self.emit_iterator_step_value_helper_result(
            &parameters.iterator,
            SyncIteratorConsumer::ArrayAccumulation,
            &mut function,
        )?;
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn emit_for_of_array_acquire_call(
        &mut self,
        source: &ValueLocals,
        function: &mut Function,
    ) -> Result<GcLocal<ArrayObject, Nullable>, EmitError> {
        let schema = self.runtime_schema();
        let realm = self.load_current_realm(function);
        let array = schema
            .call_helper(
                crate::runtime_helpers::ForOfArrayAcquireArguments::new(
                    source,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .bind(schema, schema.reserve_gc_local(function), function);
        realm.clear(function);
        Ok(array)
    }

    pub(crate) fn compile_for_of_array_acquire_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ForOfArrayAcquire);
        let p =
            self.helper_parameters::<crate::runtime_helpers::ForOfArrayAcquireParameters>(&mut f);
        let s = self.runtime_schema();
        let array = s
            .reserve_gc_local::<ArrayObject, Nullable>(&mut f)
            .initialize_null(s, &mut f);
        let generic = self.open_frame(ControlFrameKind::Block, &mut f);
        let candidate = s.reserve_gc_local(&mut f).initialize(
            p.source.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(generic),
                &mut f,
            ),
            &mut f,
        );
        self.emit_fast_array_for_of_protectors_or_branch(&candidate, generic, &mut f)?;
        array.replace(candidate.load(s, &mut f).nullable(), &mut f);
        candidate.clear(&mut f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        array.load(s, &mut f);
        array.clear(&mut f);
        self.clear_helper_execution_realm(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(crate) fn compile_for_of_dense_hole_read_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ForOfDenseHoleRead);
        let p =
            self.helper_parameters::<crate::runtime_helpers::ForOfDenseHoleReadParameters>(&mut f);
        let s = self.runtime_schema();
        let result = s.reserve_completion(&mut f);
        let done = self.open_frame(ControlFrameKind::Block, &mut f);
        if !self.is_pruned_for_size() {
            // A packed miss is a known hole. Descriptor-backed arrays can still
            // have own data at every index, so probe those slots before forming a key.
            s.array_storage_is_packed(&p.array, &mut f);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, &mut f);
            let found = s.reserve_i32_local(&mut f);
            self.emit_array_own_indexed_value(&p.array, p.index, result.value(), found, &mut f);
            result.set_normal(result.value(), &mut f);
            found.load(&mut f);
            s.release_i32_local(found, &mut f);
            self.emit_branch_if_to_target(done, &mut f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let negative = s.reserve_i32_local(&mut f);
        negative.set_constant(0, &mut f);
        let text = s
            .call_helper(
                crate::runtime_helpers::IntegerDecimalStringArguments::new(p.index, negative),
                self.runtime_helper_base()?,
                &mut f,
            )
            .bind(s, s.reserve_gc_local(&mut f), &mut f);
        s.release_i32_local(negative, &mut f);
        let key = crate::operations::PropertyKeyLocals::from_string(s, &text, &mut f);
        text.clear(&mut f);
        let receiver = s.reserve_value_local(&mut f);
        receiver.set_reference(&p.array, s, &mut f);
        self.emit_object_read(&receiver, &receiver, &key, &result, &mut f)?;
        key.clear(&mut f);
        receiver.clear(&mut f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        result.emit(&mut f);
        result.clear(&mut f);
        self.clear_helper_execution_realm(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(super) fn emit_for_of_iterator_acquire_call(
        &mut self,
        source: &ValueLocals,
        function: &mut Function,
    ) -> Result<OwnedSyncIterator, EmitError> {
        let schema = self.runtime_schema();
        let realm = self.emit_execution_realm(function);
        let acquired = schema
            .call_helper(
                ForOfIteratorAcquireArguments::new(
                    source,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .bind(schema, self.completion(), function);
        realm.clear(function);
        self.emit_propagate_current_throw_if_needed(function);
        let record = schema.reserve_gc_local(function).initialize(
            acquired.load(schema, function).require_non_null(function),
            function,
        );
        acquired.clear(function);
        Ok(OwnedSyncIterator {
            record,
            consumer: SyncIteratorConsumer::ForOf,
        })
    }

    pub(crate) fn compile_for_of_iterator_acquire_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ForOfIteratorAcquire);
        let parameters = self.helper_parameters::<ForOfIteratorAcquireParameters>(&mut function);
        let schema = self.runtime_schema();
        self.completion().initialize(&mut function);
        let record = schema
            .reserve_gc_local::<IteratorRecord, Nullable>(&mut function)
            .initialize_null(schema, &mut function);
        // Keep the private record null on every abrupt edge from GetIterator.
        let exit = self.open_frame(ControlFrameKind::Block, &mut function);
        self.throw_handler_stack.push(exit);
        let acquired = self.emit_get_sync_iterator_inline(
            &parameters.source,
            SyncIteratorConsumer::ForOf,
            &mut function,
        )?;
        record.replace(
            acquired.record().load(schema, &mut function).nullable(),
            &mut function,
        );
        acquired.clear(&mut function);
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.completion().emit(&mut function);
        record.load(schema, &mut function);
        record.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn compile_for_of_iterator_step_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ForOfIteratorStep);
        let parameters = self.helper_parameters::<ForOfIteratorStepParameters>(&mut function);
        self.emit_iterator_step_value_helper_result(
            &parameters.iterator,
            SyncIteratorConsumer::ForOf,
            &mut function,
        )?;
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    fn emit_iterator_step_value_helper_result(
        &mut self,
        record: &GcLocal<IteratorRecord>,
        consumer: SyncIteratorConsumer,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let iterator = self.own_array_iterator_parameter(record, consumer, function);
        let done = schema.reserve_i32_local(function);
        let value = schema.reserve_value_local(function);
        value.set_undefined(function);
        let result = schema.reserve_completion(function);
        self.emit_sync_iterator_step_inline_into(&iterator, done, Some(&value), &result, function)?;
        result.emit(function);
        result.clear(function);
        value.clear(function);
        schema.release_i32_local(done, function);
        iterator.clear(function);
        Ok(())
    }

    pub(crate) fn compile_for_of_abrupt_close_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ForOfAbruptClose);
        let parameters = self.helper_parameters::<ForOfAbruptCloseParameters>(&mut function);
        let schema = self.runtime_schema();
        let closed = schema.reserve_completion(&mut function);
        parameters
            .fast_array
            .load(schema, &mut function)
            .is_null(&mut function);
        self.open_frame(ControlFrameKind::If, &mut function);
        let record = schema.reserve_gc_local(&mut function).initialize(
            parameters
                .iterator
                .load(schema, &mut function)
                .require_non_null(&mut function),
            &mut function,
        );
        schema
            .call_helper(
                ArrayIteratorCloseArguments::new(
                    &record,
                    &parameters.pending,
                    &parameters.caller_execution_realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                &mut function,
            )
            .store(&closed, &mut function);
        record.clear(&mut function);
        function.instruction(&Instruction::Else);
        closed.copy_from(&parameters.pending, &mut function);
        let close_done = self.open_frame(ControlFrameKind::Block, &mut function);
        let needs_close = self.open_frame(ControlFrameKind::Block, &mut function);
        self.emit_array_iterator_prototype_chain_unchanged_or_branch(needs_close, &mut function)?;
        self.emit_branch_to_target(close_done, &mut function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        // Rare path: the loop body mutated %ArrayIteratorPrototype%,
        // %IteratorPrototype%, or %Object.prototype% before an abrupt exit.
        // Materialize the live ArrayIteratorObject and run full IteratorClose.
        let arr_val = schema.reserve_value_local(&mut function);
        let arr_nn = schema.reserve_gc_local(&mut function).initialize(
            parameters
                .fast_array
                .load(schema, &mut function)
                .require_non_null(&mut function),
            &mut function,
        );
        arr_val.set_reference(&arr_nn, schema, &mut function);
        arr_nn.clear(&mut function);
        let raw_iter = schema.reserve_gc_local(&mut function).initialize(
            self.emit_array_iterator_create_from_locals(
                &arr_val,
                crate::gc_types::ArrayIterationKind::Value,
                &mut function,
            )?,
            &mut function,
        );
        arr_val.clear(&mut function);
        schema.field(ArrayIteratorObjectSchema::NEXT_INDEX).write(
            &raw_iter,
            GcOperand::i64_local(parameters.fast_index),
            schema,
            &mut function,
        );
        let iter_val = schema.reserve_value_local(&mut function);
        iter_val.set_reference(&raw_iter, schema, &mut function);
        raw_iter.clear(&mut function);
        self.emit_iterator_close_with_completion(
            &iter_val,
            &parameters.pending,
            &closed,
            &mut function,
        )?;
        iter_val.clear(&mut function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        closed.emit(&mut function);
        closed.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}

#[cfg(test)]
mod tests {
    use super::CompletionKind;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{
        KnownCustom, Name, Operator, Parser, Payload, TypeRef, Validator, WasmFeatures,
    };

    #[test]
    fn for_of_close_calls_one_runtime_body_only_inside_the_abrupt_arm() {
        let source = "for (var value of [1, 2]) { if (value === 1) continue; break; }";
        let script = parse(source, ParseOptions::script()).unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&script)).unwrap();
        let runtime = artifact.runtime().unwrap();
        let mut export = None;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(runtime.bytes())
        {
            if let Payload::CustomSection(section) = payload.unwrap() {
                if let KnownCustom::Name(names) = section.as_known() {
                    for subsection in names {
                        if let Name::Function(map) = subsection.unwrap() {
                            for name in map {
                                let name = name.unwrap();
                                if name.name == "helper::for_of_abrupt_close" {
                                    assert!(export.replace(format!("f{}", name.index)).is_none());
                                }
                            }
                        }
                    }
                }
            }
        }
        let export = export.expect("one named helper in R");
        let mut helper = None;
        let mut calls = 0;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(reader) => {
                    let functions = reader
                        .into_imports()
                        .map(Result::unwrap)
                        .filter(|row| matches!(row.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)));
                    for (index, row) in functions.enumerate() {
                        if row.module == crate::RUNTIME_IMPORT_NAMESPACE && row.name == export {
                            assert!(helper.replace(index as u32).is_none());
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let operators = crate::tests::emitted_operators(&body);
                    let mut abrupt_arms = Vec::new();
                    for (index, op) in operators.iter().enumerate() {
                        match op {
                            Operator::If { .. } => abrupt_arms.push(matches!(
                                &operators[..index],
                                [.., Operator::I32Const { value }, Operator::I32Ne]
                                    if *value == CompletionKind::Normal.code() as i32
                            )),
                            Operator::Block { .. }
                            | Operator::Loop { .. }
                            | Operator::TryTable { .. } => abrupt_arms.push(false),
                            Operator::Else => *abrupt_arms.last_mut().unwrap() = false,
                            Operator::End => {
                                abrupt_arms.pop();
                            }
                            Operator::Call { function_index }
                                if Some(*function_index) == helper =>
                            {
                                assert!(
                                    abrupt_arms.contains(&true),
                                    "normal iteration cannot call close"
                                );
                                calls += 1;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        assert_eq!(calls, 1, "one abrupt-close site for the loop");
    }

    #[test]
    fn fallback_for_of_keeps_generic_iteration_and_abrupt_close() {
        let parsed = parse(
            "function scan(xs) { var n = Math.imul(2, 3) + 1;
             for (const x of xs) { if (x) break; } return n; } scan(globalThis.xs);",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&parsed)).unwrap();
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(&artifact.bytes)
            .unwrap();
        let names = crate::tests::function_names_in_bytes(artifact.runtime().unwrap().bytes());
        let mut imports = Vec::new();
        let mut sizes = artifact.function_sizes.iter();
        let mut seen = [false; 2];
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for row in section.into_imports().map(Result::unwrap) {
                        if matches!(row.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                            let name = if row.module == crate::RUNTIME_IMPORT_NAMESPACE {
                                let index: u32 =
                                    row.name.strip_prefix('f').unwrap().parse().unwrap();
                                names.get(&index).map(String::as_str)
                            } else {
                                None
                            };
                            imports.push(name);
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let name = &sizes.next().unwrap().name;
                    if !name.starts_with("js::scan#") {
                        continue;
                    }
                    let cold = name.ends_with("$builtin-fallback");
                    let ops = crate::tests::emitted_operators(&body);
                    let calls = |name: &str| {
                        ops.iter().any(|op| {
                            matches!(op, Operator::Call { function_index }
                        if imports.get(*function_index as usize) == Some(&Some(name)))
                        })
                    };
                    assert_eq!(calls("helper::for_of_array_acquire"), !cold);
                    assert_eq!(calls("helper::for_of_dense_hole_read"), !cold);
                    assert!(!calls("helper::integer_decimal_string"));
                    assert!(calls("helper::for_of_iterator_acquire"));
                    assert!(calls("helper::for_of_iterator_step"));
                    assert!(calls("helper::for_of_abrupt_close"));
                    seen[usize::from(cold)] = true;
                }
                _ => {}
            }
        }
        assert_eq!(seen, [true, true]);
    }
}
