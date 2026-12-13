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
    caller_realm: GcLocal<RealmRecord>,
    realm: GcLocal<RealmRecord, Nullable>,
    narrow: FunctionLocal<LocalArgumentsCallable, Nullable>,
    wide: FunctionLocal<WideLocalArgumentsCallable, Nullable>,
    extended: FunctionLocal<ExtendedLocalArgumentsCallable, Nullable>,
    dispatch: I32Local,
    preserves_realm: I32Local,
}

enum ArrayCallbackDispatch {
    Narrow = 0,
    Wide = 1,
    Extended = 2,
    General = 3,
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
            caller_realm: self.load_current_realm(f),
            realm: s.reserve_gc_local(f).initialize_null(s, f),
            narrow: s.reserve_function_local(f).initialize_null(f),
            wide: s.reserve_function_local(f).initialize_null(f),
            extended: s.reserve_function_local(f).initialize_null(f),
            dispatch: s.reserve_i32_local(f),
            preserves_realm: s.reserve_i32_local(f),
        };
        prepared
            .dispatch
            .set_constant(ArrayCallbackDispatch::General as i32, f);
        // The general Call path manages its own realm.
        prepared.preserves_realm.set_constant(1, f);
        if self.is_pruned_for_size() {
            return prepared;
        }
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
        let prepared_entry = self.open_frame(ControlFrameKind::Block, f);
        s.field(ExecutableCodeSchema::KIND).read(&code, s, f);
        f.instruction(&Instruction::I32Const(
            ExecutableCodeKind::JavaScript.encode(),
        ));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(prepared_entry, f);

        // Publication installs at most one local-arguments role. Wide can
        // observe the actual count, while narrow and extended cannot.
        let selected = self.open_frame(ControlFrameKind::Block, f);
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
                self.emit_branch_to_target(selected, f);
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
        prepared.extended.load(f).is_null(f);
        self.emit_branch_if_to_target(prepared_entry, f);
        prepared
            .dispatch
            .set_constant(ArrayCallbackDispatch::Extended as i32, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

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
        prepared.realm.load(s, f);
        prepared.caller_realm.load(s, f);
        f.instruction(&Instruction::RefEq);
        // A strict callback can make a proper tail call to a foreign
        // function and leave its realm active, even on Throw.
        s.field(FunctionObjectSchema::STRICT).read(&callable, s, f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        prepared.preserves_realm.store(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        code.clear(f);
        callable.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        prepared
    }

    /// Dispatch through the entry chosen before the element loop.
    pub(super) fn emit_invoke_prepared_array_callback(
        &mut self,
        prepared: &PreparedArrayCallback<'_>,
        this_arg: &ValueLocals,
        arguments: &[&ValueLocals],
        pending: &CompletionLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if self.is_pruned_for_size() {
            return self.emit_array_callback_vector_call(
                prepared.callback,
                this_arg,
                arguments,
                pending,
                f,
            );
        }
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let general = self.open_frame(ControlFrameKind::Block, f);
        prepared.preserves_realm.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.unlikely(&Instruction::If(wasm_encoder::BlockType::Empty));
        let realm = s
            .reserve_gc_local(f)
            .initialize(prepared.realm.load(s, f).require_non_null(f), f);
        self.replace_current_realm(&realm, f);
        realm.clear(f);
        f.instruction(&Instruction::End);

        f.instruction(&Instruction::Block(BlockType::Empty));
        let unwind_done = f.label_depth();
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        f.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
        ));
        let called = self.open_frame(ControlFrameKind::Block, f);
        let extended = self.open_frame(ControlFrameKind::Block, f);
        let wide = self.open_frame(ControlFrameKind::Block, f);
        let narrow = self.open_frame(ControlFrameKind::Block, f);
        prepared.dispatch.load(f);
        f.branch_table_to_labels(
            [narrow, wide, extended].map(|target| self.local_branch_label(target)),
            self.local_branch_label(general),
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_array_source_callback_call(
            prepared,
            &prepared.narrow,
            this_arg,
            arguments,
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
            pending,
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End); // try_table
        f.branch_to_label(unwind_done);
        f.instruction(&Instruction::End); // $unwind (result exnref)
        f.rarely_reached();
        prepared.preserves_realm.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.unlikely(&Instruction::If(wasm_encoder::BlockType::Empty));
        self.replace_current_realm(&prepared.caller_realm, f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::ThrowRef);
        f.instruction(&Instruction::End); // $unwind_done
        prepared.preserves_realm.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.unlikely(&Instruction::If(wasm_encoder::BlockType::Empty));
        self.replace_current_realm(&prepared.caller_realm, f);
        f.instruction(&Instruction::End);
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
        let this_eq = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(this_arg, &this_eq, f);
        let mut arg_eqs = Vec::with_capacity(passed.len());
        for argument in passed {
            let eq = s.reserve_eqref_local(f);
            self.emit_pack_value_to_eqref(argument, &eq, f);
            arg_eqs.push(eq);
        }
        s.emit_eq_call_catching(pending, self.runtime_helper_base, f, |f| {
            prepared.callable.load(s, f).require_non_null(f);
            this_eq.load(f);
            let _ = s.packed_undefined(f); // newTarget
            for argument in &arg_eqs {
                argument.load(f);
            }
            for _ in passed.len()..arity.slot_count() {
                let _ = s.packed_undefined(f);
            }
            if arity.projection_parameters().is_some() {
                f.instruction(&Instruction::I32Const(passed.len() as i32));
                f.instruction(&Instruction::RefNull(
                    s.reference_type::<ValueArray>(GcNullability::Nullable)
                        .heap_type,
                ));
            }
            prepared.caller_realm.load(s, f);
            self.current_program().reference(s, f);
            s.call_eq_reference(&entry, f)
        });
        for eq in arg_eqs.into_iter().rev() {
            eq.release(f);
        }
        this_eq.release(f);
        entry.clear(f);
    }
}

impl PreparedArrayCallback<'_> {
    pub(super) fn clear(self, schema: &RuntimeSchema, f: &mut Function) {
        schema.release_i32_local(self.preserves_realm, f);
        schema.release_i32_local(self.dispatch, f);
        self.extended.clear(f);
        self.wide.clear(f);
        self.narrow.clear(f);
        self.realm.clear(f);
        self.caller_realm.clear(f);
        self.callable.clear(f);
    }
}

#[cfg(test)]
mod tests {
    use scriptw_front::{parse, ParseOptions};
    use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};
    use wasmparser::{Operator, Parser, Payload, TypeRef, Validator};

    // The checks in the script double as a runtime fixture for the coordinator.
    const CALLBACK_MUTATION_AND_REALM: &str = r#"
        const a = [1, 2, 3, 4];
        const b = a.map(function (value, index) {
            if (index === 0) {
                a.length = 2;
                delete a[1];
                Object.defineProperty(Array.prototype, "1", {
                    configurable: true, writable: true, value: 8
                });
                Object.defineProperty(a, "3", {
                    configurable: true, get() { return 9; }
                });
                a[6] = 100;
            }
            return value * 2;
        });
        delete Array.prototype[1];
        if (b.length !== 4 || b[0] !== 2 || b[1] !== 16 || (2 in b) || b[3] !== 18)
            throw new Error("map must keep the original extent and read live properties");

        const c = [{}, {x: 1}, {x: 2}];
        if (c.findIndex(function (value, index) {
            if (index === 0) delete c[1];
            return value === undefined;
        }) !== 1)
            throw new Error("find must visit deleted elements");
        const values = [1, 2, 3, 4, 5, 6];
        if (values.filter(x => x > 0).reduce((a, b) => a + b, 0) !== 21)
            throw new Error("filter must grow and publish the packed result");

        const writes = [];
        const escaping = new Proxy({}, {
            defineProperty(target, key, desc) {
                writes.push(key);
                return Reflect.defineProperty(target, key, desc);
            }
        });
        const custom = [5, 6];
        custom.constructor = { [Symbol.species]: function () { return escaping; } };
        if (custom.map(function (value, i) {
            if (i === 1 && escaping[0] !== 5) throw new Error("custom species observes writes");
            return value;
        }) !== escaping || writes.join(",") !== "0,1")
            throw new Error("custom species must use CreateDataProperty");

        const other = $262.createRealm().global;
        const remoteMap = other.Array.prototype.map;
        const foreignResult = remoteMap.call([1, 2], function (value) {
            if (this !== globalThis) throw new Error("sloppy callback realm");
            return value + 1;
        });
        if (Object.getPrototypeOf(foreignResult) !== other.Array.prototype || foreignResult[1] !== 3)
            throw new Error("map realm after cross-realm callback");
        const thrown = {};
        try {
            remoteMap.call([1], function (value) { throw thrown; });
            throw new Error("callback must throw");
        } catch (error) {
            if (error !== thrown) throw error;
        }
    "#;

    #[test]
    fn shared_array_map_dispatches_callbacks_inside_one_element_loop() {
        let source = parse(CALLBACK_MUTATION_AND_REALM, ParseOptions::script()).unwrap();
        let artifact = crate::emit(&lower_with_host_surface_policy(
            &source,
            HostSurfacePolicy::Test262,
        ))
        .unwrap();
        let r = artifact.runtime().unwrap();
        Validator::new_with_features(crate::runtime_artifact::program_validation_features())
            .validate_all(&artifact.bytes)
            .unwrap();

        let mut map_index = None;
        let mut imports = 0;
        let mut bodies = Vec::new();
        for payload in
            crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(r.bytes())
        {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    imports += section
                        .into_imports()
                        .filter(|import| {
                            matches!(
                                import.as_ref().unwrap().ty,
                                TypeRef::Func(_) | TypeRef::FuncExact(_)
                            )
                        })
                        .count() as u32;
                }
                Payload::CustomSection(section) => {
                    let wasmparser::KnownCustom::Name(subsections) = section.as_known() else {
                        continue;
                    };
                    for subsection in subsections {
                        let wasmparser::Name::Function(names) = subsection.unwrap() else {
                            continue;
                        };
                        for name in names {
                            let name = name.unwrap();
                            if name.name == "builtin::Array.prototype.map" {
                                assert!(map_index.replace(name.index).is_none());
                            }
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => bodies.push(body),
                _ => {}
            }
        }
        let body = &bodies[(map_index.expect("R owns Array.prototype.map") - imports) as usize];
        let ops = crate::tests::emitted_operators(body);
        let mut loops = Vec::new();
        for (start, op) in ops.iter().enumerate() {
            if !matches!(op, Operator::Loop { .. }) {
                continue;
            }
            let mut depth = 1;
            for (end, op) in ops.iter().enumerate().skip(start + 1) {
                match op {
                    Operator::Block { .. }
                    | Operator::Loop { .. }
                    | Operator::If { .. }
                    | Operator::TryTable { .. } => depth += 1,
                    Operator::End => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    let operators = &ops[start + 1..end];
                    let direct = operators
                        .iter()
                        .filter(|op| matches!(op, Operator::CallRef { .. }))
                        .count();
                    if direct != 0 {
                        loops.push((direct, operators));
                    }
                    break;
                }
            }
        }
        let [(direct, ops)] = loops.as_slice() else {
            panic!("one element loop must own all callback entry calls");
        };
        assert_eq!(*direct, 3);
        assert!(ops.iter().any(|op| matches!(op, Operator::ArrayGet { .. })));
        let dispatch = ops
            .iter()
            .position(|op| matches!(op, Operator::BrTable { targets } if targets.len() == 3))
            .expect("one dispatch table selects the narrow, wide, extended or general entry");
        let last_direct = ops
            .iter()
            .rposition(|op| matches!(op, Operator::CallRef { .. }))
            .unwrap();
        let guarded_realm_write = |ops: &[Operator<'_>]| {
            ops.windows(3).enumerate().find_map(|(start, window)| {
                let [Operator::LocalGet { local_index }, Operator::I32Eqz, Operator::If { .. }] =
                    window
                else {
                    return None;
                };
                ops[start + 3..]
                    .iter()
                    .take_while(|op| !matches!(op, Operator::End))
                    .any(|op| matches!(op, Operator::GlobalSet { .. }))
                    .then_some(*local_index)
            })
        };
        let guard = guarded_realm_write(&ops[..dispatch]).expect("guarded realm switch");
        assert_eq!(
            guarded_realm_write(&ops[last_direct + 1..]),
            Some(guard),
            "realm switch and restore must share a guard"
        );
    }
}
