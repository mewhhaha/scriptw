//! A wide source entry can receive an unbound receiver from typed Call.

use super::*;
use crate::gc_types::{JavaScriptObject, RealmRecordSchema, StoredValue};

impl FunctionBuilder<'_> {
    pub(super) fn emit_bind_local_sloppy_receiver(
        &mut self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let receiver = self
            .body_entry_locals()
            .expect("typed source activation owns its receiver")
            .this_value_eq()
            .expect("typed source activation uses a packed receiver");
        // The vector adapter and ordinary Construct can already supply an
        // object. Binding that object again is identity.
        receiver.test_reference::<JavaScriptObject>(schema, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let normalized = schema.reserve_value_local(function);
        self.body_entry_locals()
            .unwrap()
            .this_value_eq()
            .unwrap()
            .is_nullish(schema, function);
        self.open_frame(ControlFrameKind::If, function);
        let realm = self.emit_execution_realm(function);
        let global_this = schema.reserve_gc_local(function).initialize(
            schema
                .field(RealmRecordSchema::GLOBAL_THIS)
                .read(&realm, schema, function)
                .reference()
                .require_non_null(function),
            function,
        );
        schema
            .struct_type::<StoredValue>()
            .read_into(&global_this, &normalized, schema, function);
        global_this.clear(function);
        realm.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_unpack_eqref_into_value(
            self.body_entry_locals()
                .unwrap()
                .this_value_eq()
                .unwrap(),
            &normalized,
            function,
        );
        let pending = schema.reserve_completion(function);
        self.emit_value_to_current_function_realm_object_locals(&normalized, &pending, function)?;
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        if self.is_throwing_return_abi() {
            self.emit_js_throw_value(pending.value(), function);
        } else {
            pending.emit(function);
            function.instruction(&Instruction::Return);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        normalized.copy_from(pending.value(), function);
        pending.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_pack_value_to_eqref(
            &normalized,
            self.body_entry_locals()
                .unwrap()
                .this_value_eq()
                .unwrap(),
            function,
        );
        // Environment setup may already have copied the incoming receiver.
        // Replace the lexical-this cell before any parameter or source code
        // runs, so arrows created by the body observe the bound receiver.
        if let Some(slot) = self.owned_env_slot(LEXICAL_THIS_NAME) {
            self.write_env_slot_from_locals(slot, 0, &normalized, function);
        }
        normalized.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }
}
