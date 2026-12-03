//! An activation may write only its original, still-mutable legacy property.

use super::*;
use crate::gc_types::{LegacyReflectionPropertyStateSchema, PropertyEntrySchema};
use crate::heap::DescriptorMask;
use crate::runtime_helpers::{
    HelperParameters, LegacyReflectionDescriptorParameters, RuntimeHelperId,
};

pub(super) struct ReflectionProperty {
    pub(super) state: GcLocal<LegacyReflectionPropertyState, Nullable>,
    pub(super) previous_value: GcLocal<PropertyValue, Nullable>,
}

impl ReflectionProperty {
    pub(super) fn capture(
        state: GcLocal<LegacyReflectionPropertyState, Nullable>,
        schema: &RuntimeSchema,
        function: &mut Function,
        capture: impl FnOnce(
            &GcLocal<LegacyReflectionPropertyState>,
            &mut Function,
        ) -> GcStackReference<PropertyValue, Nullable>,
    ) -> Self {
        let previous_value = schema
            .reserve_gc_local(function)
            .initialize_null(schema, function);
        let property = Self {
            state,
            previous_value,
        };
        property.when_present(schema, function, |state, f| {
            property.previous_value.replace(capture(state, f), f);
        });
        property
    }

    pub(super) fn when_present(
        &self,
        schema: &RuntimeSchema,
        function: &mut Function,
        emit: impl FnOnce(&GcLocal<LegacyReflectionPropertyState>, &mut Function),
    ) {
        function.instruction(&Instruction::Block(BlockType::Empty));
        let state = schema.reserve_gc_local(function).initialize(
            self.state
                .non_null_or_branch(function.label_depth(), function),
            function,
        );
        emit(&state, function);
        state.clear(function);
        function.instruction(&Instruction::End);
    }

    pub(super) fn expected_value(
        state: &GcLocal<LegacyReflectionPropertyState>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<PropertyValue, Nullable> {
        schema
            .field(LegacyReflectionPropertyStateSchema::EXPECTED_VALUE)
            .read(state, schema, function)
            .reference()
    }

    pub(super) fn write_live(
        state: &GcLocal<LegacyReflectionPropertyState>,
        descriptor: &GcLocal<PropertyDescriptor>,
        value: GcStackReference<PropertyValue>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let stored = schema
            .reserve_gc_local(function)
            .initialize(value, function);
        schema.field(PropertyDescriptorSchema::VALUE).write(
            descriptor,
            GcOperand::reference(&stored, schema),
            schema,
            function,
        );
        schema
            .field(LegacyReflectionPropertyStateSchema::EXPECTED_VALUE)
            .write(
                state,
                GcOperand::nullable_reference(&stored, schema),
                schema,
                function,
            );
        stored.clear(function);
    }

    pub(super) fn clear(self, function: &mut Function) {
        self.previous_value.clear(function);
        self.state.clear(function);
    }

    // The descriptor the property's entry record holds now: what a fresh own
    // lookup of the key would select while the property lives, and a
    // descriptor no property owns once it was deleted. Only reads; it can
    // neither enter JavaScript nor invoke a Get.
    fn current_descriptor(
        state: &GcLocal<LegacyReflectionPropertyState>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcLocal<PropertyDescriptor> {
        // Publication fills ENTRY, DESCRIPTOR and EXPECTED_VALUE together and
        // retirement clears all three, so a live owner has its entry.
        let entry = schema.reserve_gc_local(function).initialize(
            schema
                .field(LegacyReflectionPropertyStateSchema::ENTRY)
                .read(state, schema, function)
                .reference()
                .require_non_null(function),
            function,
        );
        let descriptor = schema.reserve_gc_local(function).initialize(
            schema
                .field(PropertyEntrySchema::DESCRIPTOR)
                .read(&entry, schema, function)
                .reference(),
            function,
        );
        entry.clear(function);
        descriptor
    }

    /// Every R path uses the same ownership test. Execute the live operation
    /// inside the guard to avoid another Wasm call on publication and restore.
    pub(super) fn with_owned_descriptor(
        state: &GcLocal<LegacyReflectionPropertyState>,
        schema: &RuntimeSchema,
        function: &mut Function,
        emit: impl FnOnce(&GcLocal<PropertyDescriptor>, &mut Function),
    ) {
        let owned = schema
            .reserve_gc_local::<PropertyDescriptor, Nullable>(function)
            .initialize(
                schema
                    .field(LegacyReflectionPropertyStateSchema::DESCRIPTOR)
                    .read(state, schema, function)
                    .reference(),
                function,
            );
        owned.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        let descriptor = schema.reserve_gc_local(function).initialize(
            owned.load(schema, function).require_non_null(function),
            function,
        );
        let current = ReflectionProperty::current_descriptor(state, schema, function);
        let expected = schema
            .reserve_gc_local::<PropertyValue, Nullable>(function)
            .initialize(
                schema
                    .field(LegacyReflectionPropertyStateSchema::EXPECTED_VALUE)
                    .read(state, schema, function)
                    .reference(),
                function,
            );
        // Compare the raw owner token: resolving a deferred value must never
        // revive legacy reflection after a user replacement.
        let actual = schema
            .reserve_gc_local::<PropertyValue, NonNullable>(function)
            .initialize(
                schema
                    .field(PropertyDescriptorSchema::VALUE)
                    .read(&descriptor, schema, function)
                    .reference(),
                function,
            );
        current.load(schema, function);
        owned.load(schema, function);
        function.instruction(&Instruction::RefEq);
        let flags = schema.reserve_i32_local(function);
        schema
            .field(PropertyDescriptorSchema::FLAGS)
            .read(&descriptor, schema, function)
            .store(flags, function);
        flags.load(function);
        function.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        flags.load(function);
        function.instruction(&Instruction::I32Const(
            DescriptorMask::CONFIGURABLE
                .union(DescriptorMask::WRITABLE)
                .as_i32(),
        ));
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        actual.load(schema, function);
        expected.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32And);
        schema.release_i32_local(flags, function);
        actual.clear(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        emit(&descriptor, function);
        function.instruction(&Instruction::Else);
        // A user definition, deletion or freeze owns the observed value now.
        // Do not revive it at a later entry, and release the old active roots.
        schema
            .field(LegacyReflectionPropertyStateSchema::ENTRY)
            .write(state, GcOperand::null(schema), schema, function);
        schema
            .field(LegacyReflectionPropertyStateSchema::DESCRIPTOR)
            .write(state, GcOperand::null(schema), schema, function);
        schema
            .field(LegacyReflectionPropertyStateSchema::EXPECTED_VALUE)
            .write(state, GcOperand::null(schema), schema, function);
        function.instruction(&Instruction::End);
        expected.clear(function);
        current.clear(function);
        descriptor.clear(function);
        function.instruction(&Instruction::End);
        owned.clear(function);
    }
}

impl FunctionBuilder<'_> {
    /// A user replacement, deletion or freeze permanently retires the original
    /// descriptor. Neither inspection nor retirement can invoke JavaScript.
    pub(crate) fn compile_legacy_reflection_descriptor_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::LegacyReflectionDescriptor);
        let function = &mut f;
        let p = self.helper_parameters::<LegacyReflectionDescriptorParameters>(function);
        let state = &p.state;
        let schema = self.runtime_schema();
        let live = schema
            .reserve_gc_local::<PropertyDescriptor, Nullable>(function)
            .initialize_null(schema, function);
        ReflectionProperty::with_owned_descriptor(
            state,
            schema,
            function,
            |descriptor, function| {
                live.replace(descriptor.load(schema, function).nullable(), function);
            },
        );
        live.load(schema, function);
        live.clear(function);
        p.release(function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
