//! A private embedder proof for omitting an unobservable Request wrapper.
//! The caller separately admits the input metadata and the live worker method.
use super::chain::raw_ascii_hash;
use super::*;
use crate::emit::ControlTarget;

impl FunctionBuilder<'_> {
    /// Returns the worker's own stored `fetch` function, or undefined if a
    /// prototype or property cannot be proved from live, ordinary storage.
    /// There is no user code between these reads and the returned proof.
    pub(crate) fn emit_embedded_request_projection_guard(
        &mut self,
        worker: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let decline = self.open_frame(ControlFrameKind::Block, f);
        let label = self.local_branch_label(decline);
        let worker = s.reserve_non_null_gc_local(f).initialize(
            worker.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
            f,
        );
        let request = self.emit_projection_argument_or_branch::<OrdinaryObject>(2, decline, f);
        let request_parent = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&request, s, f)
                .reference(),
            f,
        );
        let expected_parent = s.reserve_value_local(f);
        self.emit_builtin_arg_to_value(3, &expected_parent, f);
        request_parent.load(s, f);
        expected_parent.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        expected_parent.clear(f);

        let context = self.emit_projection_argument_or_branch::<OrdinaryObject>(7, decline, f);
        let _ = s
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&context, s, f)
            .reference();
        request_parent.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let expected_parent = s.reserve_value_local(f);
        self.emit_builtin_arg_to_value(8, &expected_parent, f);
        request_parent.load(s, f);
        expected_parent.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        expected_parent.clear(f);

        // The unedited %Object.prototype% has no Symbol rows or requestId,
        // and its immutable prototype is null. Any edit declines, including
        // a harmless one that only the full request path needs to handle.
        self.emit_protected_prototype_holder_or_branch(
            &[ProtectedPrototype::Object],
            &request_parent,
            decline,
            f,
        )
        .clear(f);
        request_parent.clear(f);

        let storage = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&request, s, f)
                    .reference(),
                f,
            );
        let dictionary = s.reserve_non_null_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f),
            f,
        );
        storage.clear(f);
        let url = s
            .reserve_gc_local(f)
            .initialize(self.emit_interned_string_reference("url", f)?, f);
        let key = PropertyKeyLocals::from_string(s, &url, f);
        let entry = self.emit_ordinary_property_entry(&request, &key, f)?;
        key.clear(f);
        url.clear(f);
        request.clear(f);
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, f);
        entry.clear(f);
        descriptor.load(s, f).is_null(f);
        self.emit_branch_if_to_target(decline, f);
        s.field(PropertyDescriptorSchema::FLAGS)
            .read(&descriptor, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let expected_getter =
            self.emit_projection_argument_or_branch::<FunctionObject>(4, decline, f);
        let getter = s
            .field(PropertyDescriptorSchema::GETTER)
            .read(&descriptor, s, f)
            .reference();
        s.field(StoredValueSchema::REFERENCE).read_top(getter, f);
        expected_getter.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        expected_getter.clear(f);
        descriptor.clear(f);

        // The two assignments on the fresh Request would otherwise reach an
        // inherited setter or fail on an inherited non-writable data property.
        for argument in [5, 6] {
            let symbol =
                self.emit_projection_argument_or_branch::<SymbolValue>(argument, decline, f);
            let entry = s
                .reserve_gc_local::<PropertyEntry, Nullable>(f)
                .initialize_null(s, f);
            let absent = self.open_frame(ControlFrameKind::Block, f);
            self.emit_walk_dictionary_entry_or_branch(
                &dictionary,
                ChainKey::Symbol(&symbol),
                &entry,
                absent,
                decline,
                f,
            );
            self.emit_branch_to_target(decline, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            entry.clear(f);
            symbol.clear(f);
        }
        dictionary.clear(f);

        // ExecutionContext is still constructed before calling the worker.
        // Its public assignment must be unable to invoke an inherited setter
        // that could invalidate the Request or worker facts above.
        let value = s.reserve_value_local(f);
        let (name, hash) = self.emit_projection_key("requestId", f)?;
        self.emit_header_own_lookup(
            &context,
            ChainKey::String { name: &name, hash },
            &value,
            decline,
            decline,
            f,
        );
        s.release_i64_local(hash, f);
        name.clear(f);
        context.clear(f);

        let (name, hash) = self.emit_projection_key("fetch", f)?;
        let found = self.open_frame(ControlFrameKind::Block, f);
        self.emit_header_own_lookup(
            &worker,
            ChainKey::String { name: &name, hash },
            &value,
            found,
            decline,
            f,
        );
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let fetch = s.reserve_non_null_gc_local(f).initialize(
            value.sealed_reference_or_branch::<FunctionObject>(s, label, f),
            f,
        );
        self.completion().value().set_reference(&fetch, s, f);
        fetch.clear(f);
        s.release_i64_local(hash, f);
        name.clear(f);
        value.clear(f);
        worker.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_projection_argument_or_branch<T: JavaScriptReference>(
        &self,
        index: usize,
        decline: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<T> {
        let s = self.runtime_schema();
        let value = s.reserve_value_local(f);
        self.emit_builtin_arg_to_value(index, &value, f);
        let reference = s.reserve_non_null_gc_local(f).initialize(
            value.sealed_reference_or_branch::<T>(s, self.local_branch_label(decline), f),
            f,
        );
        value.clear(f);
        reference
    }

    fn emit_projection_key(
        &self,
        text: &str,
        f: &mut Function,
    ) -> Result<(GcLocal<StringValue>, I64Local), EmitError> {
        let s = self.runtime_schema();
        let string = s
            .reserve_gc_local(f)
            .initialize(self.emit_interned_string_reference(text, f)?, f);
        let hash = s.reserve_i64_local(f);
        hash.set_constant(raw_ascii_hash(text), f);
        Ok((string, hash))
    }
}
