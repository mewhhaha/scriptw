use super::*;
use crate::functions::CallContinuation;
use crate::runtime_helpers::{DecodeUriComponentPlusToSpaceArguments, LocalCall1Arguments};

impl FunctionBuilder<'_> {
    pub(crate) fn try_emit_decode_uri_component_plus_to_space(
        &mut self,
        callee: &ValueLocals,
        callee_expression: &TypedExpr,
        arguments: &[TypedExpr],
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some(stage) = decode_form_argument(callee_expression, arguments) else {
            return Ok(false);
        };
        let s = self.runtime_schema();
        let input = s.reserve_value_local(function);
        self.compile_expr_to_value(stage.split.receiver, &input, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        let pending = s.reserve_completion(function);
        let realm = self.load_current_realm(function);
        s.call_helper(
            DecodeUriComponentPlusToSpaceArguments::new(
                callee,
                &input,
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            function,
        )
        .store(&pending, function);
        realm.clear(function);
        // The helper produces a String, a native error object, or its
        // Undefined decline sentinel. Both completed routes share propagation.
        pending.value().tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        function.rarely_reached();
        let replacement = s.reserve_value_local(function);
        self.emit_unfused_decode_argument(&stage, &input, &replacement, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        let receiver = s.reserve_value_local(function);
        receiver.set_undefined(function);
        match continuation {
            CallContinuation::Continue => {
                let realm = self.load_current_realm(function);
                let callee_eq = s.reserve_eqref_local(function);
                self.emit_pack_value_to_eqref(callee, &callee_eq, function);
                let receiver_eq = s.reserve_eqref_local(function);
                receiver_eq.set_undefined(s, function);
                let replacement_eq = s.reserve_eqref_local(function);
                self.emit_pack_value_to_eqref(&replacement, &replacement_eq, function);
                s.call_eq_helper_catching(
                    LocalCall1Arguments::new(
                        &callee_eq,
                        &receiver_eq,
                        &replacement_eq,
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    &pending,
                    self.runtime_helper_base()?,
                    function,
                );
                replacement_eq.release(function);
                receiver_eq.release(function);
                callee_eq.release(function);
                realm.clear(function);
            }
            CallContinuation::Return => {
                let argv = self.emit_pre_evaluated_arg_vector(&[&replacement], function);
                self.emit_prepared_tail_call(callee, &receiver, &argv, function)?;
                argv.clear(function);
            }
        }
        receiver.clear(function);
        replacement.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_propagate_pending_throw(&pending, &[callee, &input], function);
        output.copy_from(pending.value(), function);
        pending.clear(function);
        input.clear(function);
        Ok(true)
    }

    fn emit_unfused_decode_argument(
        &mut self,
        stage: &SplitJoinStage<'_>,
        input: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let split_result = self.runtime_schema().reserve_value_local(function);
        let previous = self
            .builtin_entry_guard
            .replace(crate::emit::BuiltinGuardRegion::Miss);
        let emitted = (|| {
            self.emit_original_split(&stage.split, input, &split_result, function)?;
            self.push_scope();
            let (_, id) = self.retain_expression_operand(stage.binding, &split_result, function);
            let joined = self.compile_expr_to_value(stage.body, output, function);
            self.pop_scope();
            self.release_local_binding(id, function);
            joined
        })();
        self.builtin_entry_guard = previous;
        split_result.clear(function);
        emitted
    }
}

fn decode_form_argument<'a>(
    callee: &TypedExpr,
    arguments: &'a [TypedExpr],
) -> Option<SplitJoinStage<'a>> {
    let nominated = callee.function_targets.known_targets().iter().any(|id| {
        StandardBuiltinId::from_function_id(id) == Some(StandardBuiltinId::DecodeUriComponent)
    }) || match &callee.expr {
        ExprIr::GlobalPropertyRead { name }
        | ExprIr::GlobalIdentifierRead { name }
        | ExprIr::Identifier(name) => name == "decodeURIComponent",
        ExprIr::EnvironmentIdentifier(identifier) => {
            identifier.name == "decodeURIComponent"
                && matches!(
                    identifier.operation,
                    scriptw_ir::EnvironmentIdentifierOperationIr::Read
                )
        }
        _ => false,
    };
    if !nominated {
        return None;
    }
    let [TypedExpr {
        expr: ExprIr::MaterializeBinding { name, value, body },
        ..
    }] = arguments
    else {
        return None;
    };
    let stage = SplitJoinStage::of(name, value, body)?;
    (stage.split.separator == "+" && stage.replacement == " ").then_some(stage)
}

#[cfg(test)]
mod tests {
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Name, Operator, Parser, Payload, TypeRef, Validator};

    // Keep the production call shape and cases that require all three
    // percent-free, exact-size, and UTF-8 routes in the emitted program.
    const DECODE_REGRESSION_SOURCE: &str = r#"
        function decode(value) {
            return decodeURIComponent(value.split("+").join(" "));
        }
        function strictDecode(value) {
            "use strict";
            return decodeURIComponent(value.split("+").join(" "));
        }
        function otherSeparator(value) {
            return decodeURIComponent(value.split("-").join(" "));
        }
        if (decode("plain") !== "plain" || decode("") !== "") throw "plain";
        if (decode("+first+last+") !== " first last ") throw "plus only";
        if (decode("+%2B+%F0%9F%8C%8D") !== " + 🌍") throw "literal and escaped";
        if (strictDecode("%2B+") !== "+ ") throw "strict";
        if (decode("a".repeat(300) + "+%2B") !== "a".repeat(300) + " +") throw "long";
        if (otherSeparator("a-b") !== "a b") throw "ordinary split and join";
        try {
            decode("+%ED%A0%80");
            throw "URIError expected";
        } catch (error) {
            if (!(error instanceof URIError)) throw error;
        }
        let log = "";
        let original = decodeURIComponent;
        let value = {
            split(separator) {
                log += separator;
                globalThis.decodeURIComponent = () => "replacement";
                return { join(joiner) { log += joiner; return "%2B"; } };
            },
        };
        if (decode(value) !== "+" || log !== "+ ") throw "saved outer callee";
        if (strictDecode("anything") !== "replacement") throw "tail miss";
        globalThis.decodeURIComponent = original;
        Object.defineProperty(String.prototype, Symbol.split, {
            configurable: true, value() { return ["%2B"]; }
        });
        if (decode("plain") !== "+") throw "Symbol.split miss";
        delete String.prototype[Symbol.split];
    "#;

    fn runtime_index(bytes: &[u8], target: &str) -> u32 {
        crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(bytes)
            .filter_map(|payload| match payload.expect("valid module payload") {
                Payload::CustomSection(section) => match section.as_known() {
                    wasmparser::KnownCustom::Name(names) => Some(names),
                    _ => None,
                },
                _ => None,
            })
            .flatten()
            .filter_map(|name| match name.expect("valid name subsection") {
                Name::Function(names) => Some(names),
                _ => None,
            })
            .flatten()
            .find_map(|name| {
                let name = name.expect("valid function name");
                (name.name == target).then_some(name.index)
            })
            .expect("runtime helper is named")
    }

    fn function_imports(bytes: &[u8]) -> impl Iterator<Item = wasmparser::Import<'_>> {
        crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(bytes)
            .filter_map(|payload| match payload.expect("valid module payload") {
                Payload::ImportSection(imports) => Some(imports.into_imports()),
                _ => None,
            })
            .flatten()
            .map(|import| import.expect("valid import"))
            .filter(|import| matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)))
    }

    fn function_bodies(bytes: &[u8]) -> impl Iterator<Item = wasmparser::FunctionBody<'_>> {
        crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(bytes)
            .filter_map(|payload| match payload.expect("valid module payload") {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            })
    }

    fn calls(body: &wasmparser::FunctionBody<'_>, target: u32) -> usize {
        body.get_operators_reader()
            .unwrap()
            .into_iter()
            .filter(|operator| {
                matches!(operator, Ok(Operator::Call { function_index })
                if *function_index == target)
            })
            .count()
    }

    #[test]
    fn parameterized_form_decode_emits_one_shared_helper_with_a_uri_error_route() {
        const HELPER: &str = "helper::decode_uri_component_plus_to_space";
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let program = scriptw_ir::lower(
                    &parse(DECODE_REGRESSION_SOURCE, ParseOptions::script()).unwrap(),
                );
                let artifact = crate::emit_with_intl_profile(
                    &program,
                    crate::PromiseRejectionPolicy::Ignore,
                    &scriptw_intl::IntlCompilationProfile::Minimal,
                )
                .unwrap();
                let runtime = artifact.runtime().unwrap();
                for bytes in [&artifact.bytes[..], runtime.bytes()] {
                    Validator::new_with_features(
                        crate::runtime_artifact::program_validation_features(),
                    )
                    .validate_all(bytes)
                    .unwrap();
                }
                let definition = runtime_index(runtime.bytes(), HELPER);
                let export = crate::runtime_identity::wasm_parser_with_compact_imports()
                    .parse_all(runtime.bytes())
                    .filter_map(|payload| match payload.unwrap() {
                        Payload::ExportSection(exports) => Some(exports),
                        _ => None,
                    })
                    .flatten()
                    .find_map(|export| {
                        let export = export.unwrap();
                        (export.kind == wasmparser::ExternalKind::Func
                            && export.index == definition)
                            .then_some(export.name)
                    })
                    .expect("the form decoder is exported by R");
                let import = function_imports(&artifact.bytes)
                    .position(|import| {
                        import.module == crate::RUNTIME_IMPORT_NAMESPACE && import.name == export
                    })
                    .expect("P imports the form decoder") as u32;
                for (prefix, expected) in [
                    ("js::decode#", 1),
                    ("js::strictDecode#", 1),
                    ("js::otherSeparator#", 0),
                ] {
                    let calls = artifact
                        .function_sizes
                        .iter()
                        .zip(function_bodies(&artifact.bytes))
                        .filter(|(function, _)| function.name.starts_with(prefix))
                        .map(|(_, body)| calls(&body, import))
                        .max();
                    assert_eq!(calls, Some(expected), "{prefix}");
                }
                let body = function_bodies(runtime.bytes())
                    .nth(definition as usize - function_imports(runtime.bytes()).count())
                    .unwrap();
                let error = runtime_index(runtime.bytes(), "helper::runtime_error_in_realm");
                assert!(
                    calls(&body, error) > 0,
                    "malformed UTF-8 reaches the Realm's error allocator"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
