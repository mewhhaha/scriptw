//! Actual shared runtime-operation compiler bodies.

use super::*;
use crate::runtime_helpers::{HelperParameters, StringEqualityParameters};

// P and R use the same conversion code with their own typed parameters.
macro_rules! value_conversion_helpers {
    ($pack:ident, $pack_id:ident, $pack_params:ident,
     $unpack:ident, $unpack_id:ident, $unpack_params:ident) => {
        pub(super) fn $pack(&mut self) -> Result<Function, EmitError> {
            let mut function = self.begin_helper_body(RuntimeHelperId::$pack_id);
            let schema = self.runtime_schema();
            let parameters =
                self.helper_parameters::<crate::runtime_helpers::$pack_params>(&mut function);
            let out = schema.reserve_eqref_local(&mut function);
            crate::gc_types::pack_value_to_eqref(&parameters.value, &out, schema, &mut function);
            out.load(&mut function);
            out.release(&mut function);
            parameters.release(&mut function);
            function.instruction(&Instruction::End);
            Ok(self.finish_function(function))
        }

        pub(super) fn $unpack(&mut self) -> Result<Function, EmitError> {
            let mut function = self.begin_helper_body(RuntimeHelperId::$unpack_id);
            let schema = self.runtime_schema();
            let parameters =
                self.helper_parameters::<crate::runtime_helpers::$unpack_params>(&mut function);
            let out = schema.reserve_value_local(&mut function);
            crate::gc_types::unpack_eqref_into_value(
                &parameters.packed,
                &out,
                schema,
                &mut function,
            );
            out.emit(&mut function);
            out.clear(&mut function);
            parameters.release(&mut function);
            function.instruction(&Instruction::End);
            Ok(self.finish_function(function))
        }
    };
}

impl<'a> FunctionBuilder<'a> {
    /// Compiles the registered typed Call kernel with whole values, a non-null argument list and the trusted caller Environment.
    pub(super) fn compile_function_call_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::FunctionCall);
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::FunctionCallParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_plain_function_call_dispatch(
            &parameters.callee,
            &parameters.this_value,
            &parameters.arguments,
            &result,
            &mut function,
        )?;
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles the registered raw-key Get kernel; the actual key conversion and complete abrupt result remain in this body.
    pub(super) fn compile_dynamic_property_read_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::DynamicPropertyRead);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::DynamicPropertyReadParameters>(
                &mut function,
            );
        let result = self.runtime_schema().reserve_completion(&mut function);
        let exit = self.open_frame(ControlFrameKind::Block, &mut function);
        self.compile_nullish_tagged_i32(parameters.target.tag(), &mut function)?;
        self.open_frame(ControlFrameKind::If, &mut function);
        self.emit_throw_runtime_error(
            scriptw_ir::NativeErrorKind::TypeError,
            RuntimeErrorMessage::CANNOT_READ_PROPERTIES_OF_NULL_OR_UNDEFINED,
            &result,
            &mut function,
        )?;
        self.emit_branch_to_target(exit, &mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let found = self.emit_raw_numeric_array_own_data_read(
            &parameters.target,
            &parameters.key,
            &result,
            &mut function,
        );
        found.load(&mut function);
        self.runtime_schema()
            .release_i32_local(found, &mut function);
        self.emit_branch_if_to_target(exit, &mut function);
        let character = self.emit_raw_numeric_string_index_read(
            &parameters.target,
            &parameters.key,
            &result,
            &mut function,
        );
        character.load(&mut function);
        self.runtime_schema()
            .release_i32_local(character, &mut function);
        self.emit_branch_if_to_target(exit, &mut function);
        self.emit_compact_raw_string_read(
            &parameters.target,
            &parameters.key,
            &result,
            exit,
            &mut function,
        );
        let key = self.emit_value_to_property_key_locals_or_branch(
            &parameters.key,
            &result,
            exit,
            &mut function,
        )?;
        self.emit_dynamic_property_read_with_key_locals(
            &parameters.target,
            &parameters.receiver,
            &key,
            &result,
            &mut function,
        )?;
        key.clear(&mut function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles the physical Proxy Call kernel once; recursive dispatch uses its registered declaration and preserves whole completion.
    pub(super) fn compile_proxy_call_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ProxyCall);
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::ProxyCallParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        // Helpers reach built-ins through this kernel, and built-ins reach
        // helpers that call it again (`Array.prototype.join` converting a
        // nested Array, a bound function's target): a guarded recursive edge.
        self.emit_native_recursion_guard(&result, &mut function, |builder, function| {
            builder.emit_proxy_call_dispatch(
                &parameters.callee,
                &parameters.this_value,
                &parameters.arguments,
                &result,
                function,
            )
        })?;
        self.clear_helper_execution_realm(&mut function);
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles the physical Proxy Construct kernel with whole callee/newTarget values and the actual argument list.
    pub(super) fn compile_proxy_construct_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ProxyConstruct);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ProxyConstructParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_proxy_construct_dispatch(
            &parameters.callee,
            &parameters.new_target,
            &parameters.arguments,
            &result,
            &mut function,
        )?;
        result.emit(&mut function);
        result.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compares rooted UTF-16 strings through the registered pure I32 helper
    /// signature. ASCII folding changes only A through Z code units.
    pub(super) fn compile_string_equality_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringEquality);
        let schema = self.runtime_schema();
        let parameters = self.helper_parameters::<StringEqualityParameters>(&mut function);
        let result = schema.reserve_i32_local(&mut function);
        self.emit_gc_string_equality(
            &parameters.left,
            &parameters.right,
            parameters.ascii_fold,
            result,
            &mut function,
        );
        result.load(&mut function);
        schema.release_i32_local(result, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles the ASCII narrowing leaf kernel with its stop index as the
    /// sole I32 result.
    pub(super) fn compile_ascii_narrow_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::AsciiNarrow);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::AsciiNarrowParameters>(&mut function);
        crate::gc_types::emit_ascii_narrow_kernel(
            &parameters.units,
            parameters.start,
            parameters.end,
            &parameters.bytes,
            parameters.at,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_ascii_widen_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::AsciiWiden);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::AsciiWidenParameters>(&mut function);
        crate::gc_types::emit_ascii_widen_helper_body(&parameters, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_latin1_widen_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::Latin1Widen);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::Latin1WidenParameters>(&mut function);
        crate::gc_types::emit_latin1_widen_helper_body(&parameters, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_ensure_string_code_units_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::EnsureStringCodeUnits);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::EnsureStringCodeUnitsParameters>(
                &mut function,
            );
        let _ = crate::gc_types::emit_ensure_string_code_units_body(
            &parameters.string,
            self.runtime_helper_base,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_string_raw_hash_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringRawHash);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::StringRawHashParameters>(&mut function);
        crate::gc_types::emit_string_raw_hash_body(&parameters.string, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_latin1_find_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::Latin1Find);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::Latin1FindParameters>(&mut function);
        crate::gc_types::emit_latin1_find_kernel(
            &parameters.bytes,
            parameters.start,
            parameters.end,
            parameters.byte,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_json_plain_run_latin1_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsonPlainRunLatin1);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::JsonPlainRunLatin1Parameters>(
                &mut function,
            );
        crate::gc_types::emit_json_plain_run_latin1_helper_body(&parameters, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_json_parse_plain_run_latin1_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsonParsePlainRunLatin1);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::JsonParsePlainRunLatin1Parameters>(
                &mut function,
            );
        crate::gc_types::emit_json_parse_plain_run_latin1_kernel(
            &parameters.source,
            parameters.start,
            parameters.end,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_latin1_equal_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::Latin1Equal);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::Latin1EqualParameters>(&mut function);
        crate::gc_types::emit_latin1_equal_kernel(
            &parameters.left,
            parameters.left_start,
            &parameters.right,
            parameters.right_start,
            parameters.length,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_code_unit_find_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::CodeUnitFind);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::CodeUnitFindParameters>(&mut function);
        crate::gc_types::emit_code_unit_find_kernel(
            &parameters.units,
            parameters.start,
            parameters.end,
            parameters.unit,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_json_plain_run_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsonPlainRun);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::JsonPlainRunParameters>(&mut function);
        crate::gc_types::emit_json_plain_run_helper_body(&parameters, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_json_parse_plain_run_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsonParsePlainRun);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::JsonParsePlainRunParameters>(
                &mut function,
            );
        crate::gc_types::emit_json_parse_plain_run_kernel(
            &parameters.source,
            parameters.start,
            parameters.end,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_code_unit_equal_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::CodeUnitEqual);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::CodeUnitEqualParameters>(&mut function);
        crate::gc_types::emit_code_unit_equal_kernel(
            &parameters.left,
            parameters.left_start,
            &parameters.right,
            parameters.right_start,
            parameters.length,
            schema,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    value_conversion_helpers!(
        compile_packed_eq_pack_helper,
        PackedEqPack,
        PackedEqPackParameters,
        compile_packed_eq_unpack_helper,
        PackedEqUnpack,
        PackedEqUnpackParameters
    );
    value_conversion_helpers!(
        compile_program_eq_pack_helper,
        ProgramEqPack,
        ProgramEqPackParameters,
        compile_program_eq_unpack_helper,
        ProgramEqUnpack,
        ProgramEqUnpackParameters
    );

    pub(super) fn compile_program_eq_truthy_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ProgramEqTruthy);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ProgramEqTruthyParameters>(&mut function);
        crate::gc_types::emit_packed_eq_truthy_i32(
            &parameters.packed,
            self.has_bigint(),
            self.runtime_schema(),
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_packed_eq_pack_number_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::PackedEqPackNumber);
        let schema = self.runtime_schema();
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::PackedEqPackNumberParameters>(
                &mut function,
            );
        crate::gc_types::emit_pack_number_bits_to_stack(parameters.bits, schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    fn emit_throw_cached_js_signal_exn(schema: &RuntimeSchema, function: &mut Function) {
        schema.load_js_throw_signal_exn(function);
        function.instruction(&Instruction::RefIsNull);
        function.unlikely(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        function.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::OneRef {
                tag: schema.js_exception_tag_index(),
                label: 0,
            }]),
        ));
        function.instruction(&Instruction::Throw(schema.js_exception_tag_index()));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        schema.store_js_throw_signal_exn(function);
        function.instruction(&Instruction::End);
        schema.load_js_throw_signal_exn(function);
        function.instruction(&Instruction::ThrowRef);
    }

    /// Cold runtime helper throwing a 3-lane JS exception via the zero-payload
    /// signal tag `$t0` and a cached per-Store singleton `exnref`.
    pub(super) fn compile_js_throw_value_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsThrowValue);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::JsThrowValueParameters>(&mut function);
        let packed = schema.reserve_eqref_local(&mut function);
        self.emit_pack_value_to_eqref(&parameters.value, &packed, &mut function);
        packed.load(&mut function);
        schema.store_js_active_thrown_value(&mut function);
        packed.release(&mut function);
        parameters.release(&mut function);
        Self::emit_throw_cached_js_signal_exn(schema, &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Cold runtime helper throwing an already-packed JS `eqref` via `$t0`
    /// without invoking `PackedEqPack`.
    pub(super) fn compile_js_throw_eqref_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::JsThrowEqRef);
        let schema = self.runtime_schema();
        let parameters =
            self.helper_parameters::<crate::runtime_helpers::JsThrowEqRefParameters>(&mut function);
        parameters.value.load(&mut function);
        schema.store_js_active_thrown_value(&mut function);
        parameters.release(&mut function);
        Self::emit_throw_cached_js_signal_exn(schema, &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Clears the cached singleton `exnref` signal and active thrown `eqref`
    /// globals before Store snapshot capture (Wasmtime `StoreSnapshot` rejects
    /// live non-null `exnref` globals).
    pub(super) fn compile_clear_js_throw_signal_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ClearJsThrowSignal);
        let schema = self.runtime_schema();
        schema.clear_js_throw_signal_exn(&mut function);
        schema.clear_js_active_thrown_value(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Repeated source operations amortize the full inline conversion.
    /// Elsewhere share the dispatch and keep only the reference fast path.
    pub(crate) fn inline_packed_conversion(&self) -> bool {
        self.is_source_body && !self.is_builtin_guard_miss() && self.in_static_property_loop()
    }

    pub(crate) fn emit_pack_value_to_eqref(
        &self,
        value: &ValueLocals,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        if self.inline_packed_conversion() {
            crate::gc_types::pack_value_to_eqref(
                value,
                destination,
                self.runtime_schema(),
                function,
            );
        } else {
            self.emit_pack_ref_value_to_eqref(value, destination, function);
        }
    }

    /// Compact 14-byte ref-fast pack for operands that are almost always GC
    /// references (`callee`, `receiver`, `base`): handles `tag >= String`
    /// inline with zero call and falls back to `helper::packed_eq_pack` only on
    /// primitives, avoiding full 151-byte inline pack bloat at every call site.
    pub(crate) fn emit_pack_ref_value_to_eqref(
        &self,
        value: &ValueLocals,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        if let Some(base) = self.runtime_helper_base {
            crate::gc_types::pack_value_ref_fast_or_call(
                value,
                destination,
                self.runtime_schema(),
                base,
                function,
            );
        } else {
            crate::gc_types::pack_value_to_eqref(
                value,
                destination,
                self.runtime_schema(),
                function,
            );
        }
    }

    pub(crate) fn emit_pack_number_bits_to_eqref(
        &self,
        bits: I64Local,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        if let Some(base) = self
            .runtime_helper_base
            .filter(|_| !self.inline_packed_conversion())
        {
            schema
                .call_helper(
                    crate::runtime_helpers::PackedEqPackNumberArguments::new(bits),
                    base,
                    function,
                )
                .store(destination, function);
        } else {
            crate::gc_types::pack_number_bits_to_eqref(bits, destination, schema, function);
        }
    }

    pub(crate) fn emit_pack_stored_value_to_eqref<N: GcFieldNullability>(
        &self,
        stored: &GcLocal<StoredValue, N>,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let temp = schema.reserve_value_local(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(stored, &temp, schema, function);
        self.emit_pack_value_to_eqref(&temp, destination, function);
        temp.clear(function);
    }

    pub(crate) fn emit_unpack_eqref_into_value(
        &self,
        source: &EqRefLocal,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        if self.outline_packed_eq_unpack {
            if let Some(base) = self.runtime_helper_base {
                self.runtime_schema()
                    .call_unpack_helper(source, base, function)
                    .store(destination, function);
                return;
            }
        }
        crate::gc_types::unpack_eqref_into_value(
            source,
            destination,
            self.runtime_schema(),
            function,
        );
    }

    /// Hot-path unpack: tries the call-free 7-type inline `br_on_cast` fast
    /// path (`String`, `i31`, `BoxedNumber`, `OrdinaryObject`, `Array`,
    /// `Function`, `PackedPrimitive`) before falling back to
    /// `helper::packed_eq_unpack` on rare reference layouts.
    pub(crate) fn emit_unpack_eqref_fast_into_value(
        &self,
        source: &EqRefLocal,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        if !self.outline_packed_eq_unpack || self.runtime_helper_base.is_none() {
            crate::gc_types::unpack_eqref_into_value(
                source,
                destination,
                self.runtime_schema(),
                function,
            );
            return;
        }
        if !self.inline_packed_conversion() {
            self.emit_unpack_eqref_into_value(source, destination, function);
            return;
        }
        let s = self.runtime_schema();
        function.instruction(&Instruction::Block(BlockType::Empty));
        let done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Empty));
        let slow = function.label_depth();
        crate::gc_types::unpack_eqref_inline_fast_or_branch(source, destination, slow, s, function);
        function.branch_to_label(done);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.emit_unpack_eqref_into_value(source, destination, function);
        function.instruction(&Instruction::End);
    }

    /// Compact 1-check fast-path unpack for call sites with a dominant expected
    /// return layout, falling back to `helper::packed_eq_unpack` on misses.
    pub(crate) fn emit_unpack_eqref_expected_into_value(
        &self,
        expected: crate::gc_types::ExpectedEqKind,
        source: &EqRefLocal,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        if !self.outline_packed_eq_unpack || self.runtime_helper_base.is_none() {
            crate::gc_types::unpack_eqref_into_value(
                source,
                destination,
                self.runtime_schema(),
                function,
            );
            return;
        }
        if self.is_builtin_guard_miss() {
            self.emit_unpack_eqref_into_value(source, destination, function);
            return;
        }
        let s = self.runtime_schema();
        function.instruction(&Instruction::Block(BlockType::Empty));
        let done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Empty));
        let slow = function.label_depth();
        crate::gc_types::unpack_eqref_expected_or_branch(
            expected,
            source,
            destination,
            slow,
            s,
            function,
        );
        function.branch_to_label(done);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.emit_unpack_eqref_into_value(source, destination, function);
        function.instruction(&Instruction::End);
    }

    pub(crate) fn emit_unpack_eqref_to_stored_value(
        &self,
        source: &EqRefLocal,
        function: &mut Function,
    ) -> GcStackReference<StoredValue> {
        let schema = self.runtime_schema();
        let temp = schema.reserve_value_local(function);
        self.emit_unpack_eqref_into_value(source, &temp, function);
        let stored = schema
            .struct_type::<StoredValue>()
            .from_value(&temp, function);
        temp.clear(function);
        stored
    }

    /// Both property syntax and lowered GetV can reach the same static
    /// read site. Preserve specialized length, split and Array method paths.
    pub(crate) fn packed_static_read<'ir>(
        &self,
        expr: &'ir scriptw_ir::TypedExpr,
    ) -> Option<(&'ir scriptw_ir::TypedExpr, &'ir str)> {
        let (target, name) = crate::planning::static_member(expr)?;
        if matches!(name, "length" | "0")
            || (target.possible_kinds.contains(scriptw_ir::ValueKind::Array)
                && self
                    .strings
                    .intrinsic_named_data_property(
                        crate::intrinsics::IntrinsicPropertyLayoutId::ArrayPrototype,
                        name,
                    )
                    .is_some())
        {
            return None;
        }
        let key = scriptw_ir::PropertyKeyIr::StaticString(name.to_owned());
        self.plans_static_read(target, &key)
            .then_some((target, name))
    }

    /// Evaluates `expr` directly into a non-null `PackedEqValue` (`eqref`)
    /// local, bypassing 3-lane `Value` packing for literals and expressions
    /// statically proven to produce a direct GC reference or Number.
    pub(crate) fn emit_compile_expr_to_packed_eq(
        &mut self,
        expr: &scriptw_ir::TypedExpr,
        destination: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.try_compile_packed_choice(expr, destination, function)?
            || self.try_compile_packed_call(expr, destination, function)?
        {
            return Ok(());
        }
        if let Some((target, name)) = self.packed_static_read(expr) {
            return self.compile_packed_static_read(target, name, destination, function);
        }
        match &expr.expr {
            scriptw_ir::ExprIr::Undefined => {
                let _ = schema.packed_undefined(function);
                destination.store(function);
                return Ok(());
            }
            scriptw_ir::ExprIr::Null => {
                let _ = schema.packed_null(function);
                destination.store(function);
                return Ok(());
            }
            scriptw_ir::ExprIr::Boolean(true) => {
                let _ = schema.packed_true(function);
                destination.store(function);
                return Ok(());
            }
            scriptw_ir::ExprIr::Boolean(false) => {
                let _ = schema.packed_false(function);
                destination.store(function);
                return Ok(());
            }
            scriptw_ir::ExprIr::Number(bits) => {
                let value = f64::from_bits(*bits);
                let smi = value as i32;
                if *bits != (-0.0_f64).to_bits()
                    && f64::from(smi) == value
                    && (-(1 << 30)..(1 << 30)).contains(&smi)
                {
                    function.instruction(&Instruction::I32Const(smi));
                    function.instruction(&Instruction::RefI31);
                    destination.store(function);
                } else {
                    let _ = schema
                        .struct_type::<crate::gc_types::BoxedNumber>()
                        .construct((GcOperand::i64(*bits as i64),), function);
                    destination.store(function);
                }
                return Ok(());
            }
            scriptw_ir::ExprIr::String(text) => {
                let _ = self.emit_interned_string_reference(text, function)?;
                destination.store(function);
                return Ok(());
            }
            scriptw_ir::ExprIr::GlobalPropertyRead { name } => {
                if let Some(constant) = self.immutable_global_value(name) {
                    constant.emit_packed_eq(destination, schema, function);
                    return Ok(());
                }
            }
            scriptw_ir::ExprIr::This => {
                self.compile_this_to_packed_eq(destination, function)?;
                return Ok(());
            }
            scriptw_ir::ExprIr::NewTarget => {
                self.compile_new_target_to_packed_eq(destination, function)?;
                return Ok(());
            }
            scriptw_ir::ExprIr::Arguments => {
                if let Some(storage) = self.lookup_binding(LEXICAL_ARGUMENTS_NAME) {
                    if self.binding_storage_prefers_packed(storage) {
                        self.read_binding_to_packed_eq(storage, destination, function)?;
                        return Ok(());
                    }
                }
            }
            scriptw_ir::ExprIr::Identifier(name) => {
                if name == LEXICAL_THIS_NAME {
                    self.compile_this_to_packed_eq(destination, function)?;
                    return Ok(());
                }
                if let Some(storage) = self.lookup_binding(name) {
                    if self.binding_storage_prefers_packed(storage) {
                        self.read_binding_to_packed_eq(storage, destination, function)?;
                        return Ok(());
                    }
                }
            }
            scriptw_ir::ExprIr::AssignIdentifier { name, value } => {
                if let Some(storage) = self.lookup_binding(name) {
                    if self.binding_storage_prefers_packed(storage) {
                        self.emit_compile_expr_to_packed_eq(value, destination, function)?;
                        self.write_binding_from_packed_eq_checked(storage, destination, function)?;
                        self.mirror_binding_to_global_object(name, storage, function)?;
                        return Ok(());
                    }
                }
            }
            scriptw_ir::ExprIr::OrdinaryPropertyAssignment(assignment)
                if matches!(
                    assignment.referenced_name(),
                    scriptw_ir::PropertyKeyIr::StaticString(_)
                ) =>
            {
                if let (Some(site), scriptw_ir::PropertyKeyIr::StaticString(name)) = (
                    self.planned_property_write_site(
                        assignment.base_and_receiver(),
                        assignment.referenced_name(),
                    )?,
                    assignment.referenced_name(),
                ) {
                    self.compile_static_property_assignment_to_packed_eq(
                        assignment,
                        site,
                        name,
                        destination,
                        function,
                    )?;
                    return Ok(());
                }
            }
            _ => {}
        }

        let value = schema.reserve_value_local(function);
        self.compile_expr_to_value(expr, &value, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        // Only elide live-tag inspection for syntactically tag-guaranteed
        // expression forms; `expr.possible_kinds` can be advisory (e.g.
        // configurable `arguments.length` after deletion or getter install).
        match &expr.expr {
            scriptw_ir::ExprIr::ObjectLiteral(_)
            | scriptw_ir::ExprIr::ArrayLiteral(_)
            | scriptw_ir::ExprIr::FunctionValue(_)
            | scriptw_ir::ExprIr::BigInt(_)
            | scriptw_ir::ExprIr::TypeOf { .. }
            | scriptw_ir::ExprIr::StringConcat { .. } => {
                value.reference().load(function);
                destination.store(function);
            }
            scriptw_ir::ExprIr::BinaryNumber { .. } => {
                self.emit_pack_number_bits_to_eqref(value.scalar(), destination, function);
            }
            scriptw_ir::ExprIr::LogicalNot { .. } => {
                value.scalar().load(function);
                function.instruction(&Instruction::I64Eqz);
                function.instruction(&Instruction::If(wasm_encoder::BlockType::Empty));
                let _ = schema.packed_false(function);
                destination.store(function);
                function.instruction(&Instruction::Else);
                let _ = schema.packed_true(function);
                destination.store(function);
                function.instruction(&Instruction::End);
            }
            _ => {
                self.emit_pack_value_to_eqref(&value, destination, function);
            }
        }
        value.clear(function);
        Ok(())
    }

    /// Compiles the shared Number-to-String helper.
    pub(super) fn compile_number_to_string_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::NumberToString);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::NumberToStringParameters>(&mut function);
        let result = self.emit_number_to_string_payload(parameters.bits, &mut function)?;
        parameters.release(&mut function);
        let _result = result;
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles the registered pure GC UTF-16 String-to-Number kernel and emits its sole Number-bits result.
    pub(super) fn compile_string_to_number_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::StringToNumber);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::StringToNumberParameters>(&mut function);
        let result = self.runtime_schema().reserve_i64_local(&mut function);
        self.emit_string_to_number_payload(&parameters.input, result, &mut function)?;
        result.load(&mut function);
        self.runtime_schema()
            .release_i64_local(result, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles observable ToPrimitive followed by primitive ToString, returning the complete result or throwing via `$t0`.
    pub(super) fn compile_value_to_string_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ValueToString);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ValueToStringParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_value_to_string_payload(&parameters.input, &result, &mut function)?;
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles whole-value ToNumber with its trusted caller Environment, returning Value or throwing via `$t0`.
    pub(super) fn compile_value_to_number_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ValueToNumber);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ValueToNumberParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_value_to_number_payload(&parameters.input, &result, &mut function)?;
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Compiles whole-value ToNumeric, returning Number/BigInt Value or throwing via `$t0`.
    pub(super) fn compile_value_to_numeric_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ValueToNumeric);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ValueToNumericParameters>(&mut function);
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_value_to_numeric_locals(&parameters.input, &result, &mut function)?;
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// Three registered hint-specific entries consume their actual typed
    /// parameter owners and return Value or throw via `$t0`.
    pub(super) fn compile_value_to_primitive_helper(
        &mut self,
        hint: ToPrimitiveHint,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::helper_for(hint));
        let schema = self.runtime_schema();
        let result = schema.reserve_completion(&mut function);
        match hint {
            ToPrimitiveHint::Default => {
                let parameters = self
                    .helper_parameters::<crate::runtime_helpers::ValueToPrimitiveDefaultParameters>(
                        &mut function,
                    );
                self.emit_tagged_to_primitive_locals_pending_inner(
                    hint,
                    &parameters.input,
                    &result,
                    &mut function,
                )?;
                self.emit_completion_return_values(&result, &mut function);
                parameters.release(&mut function);
            }
            ToPrimitiveHint::Number => {
                let parameters = self
                    .helper_parameters::<crate::runtime_helpers::ValueToPrimitiveNumberParameters>(
                        &mut function,
                    );
                self.emit_tagged_to_primitive_locals_pending_inner(
                    hint,
                    &parameters.input,
                    &result,
                    &mut function,
                )?;
                self.emit_completion_return_values(&result, &mut function);
                parameters.release(&mut function);
            }
            ToPrimitiveHint::String => {
                let parameters = self
                    .helper_parameters::<crate::runtime_helpers::ValueToPrimitiveStringParameters>(
                        &mut function,
                    );
                self.emit_tagged_to_primitive_locals_pending_inner(
                    hint,
                    &parameters.input,
                    &result,
                    &mut function,
                )?;
                self.emit_completion_return_values(&result, &mut function);
                parameters.release(&mut function);
            }
        }
        result.clear(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn compile_value_to_property_key_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ValueToPropertyKey);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ValueToPropertyKeyParameters>(
                &mut function,
            );
        let result = self.runtime_schema().reserve_completion(&mut function);
        self.emit_value_to_property_key_completion_inner(
            &parameters.input,
            &result,
            &mut function,
        )?;
        self.emit_completion_return_values(&result, &mut function);
        result.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}
