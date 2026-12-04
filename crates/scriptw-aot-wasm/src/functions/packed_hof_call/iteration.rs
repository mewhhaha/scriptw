//! A dense source and a private intrinsic result. A mutation during the
//! callback changes only how the next source index is read.
use super::{HofCallbackPlan, PackedHof};
use crate::data::RNamedDataProperty;
use crate::functions::*;
use crate::gc_types::{
    ArrayObject, ArrayObjectSchema, FunctionObject, GcLocal, I32Local, I64Local, Nullable,
    PackedValueTable, StoredValue, ValueLocals,
};
mod guards;
mod result;
use result::PackedResult;

impl FunctionBuilder<'_> {
    pub(super) fn emit_packed_hof_iteration(
        &mut self,
        kind: PackedHof,
        property: RNamedDataProperty,
        receiver: &ValueLocals,
        body: &HofCallbackPlan,
        output: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(f).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(s, self.local_branch_label(miss), f),
            f,
        );
        let backing = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(miss), f),
            f,
        );
        let length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, f)
            .store_i64(length, f);
        s.field(ArrayObjectSchema::COUNT).read(&array, s, f);
        length.load(f);
        f.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(miss, f);
        // Capacity may exceed length. A non-null VALUES edge uniquely identifies
        // packed value mode; occupancy equal to length proves the captured prefix.
        s.array_type::<PackedValueTable>().length(&backing, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        length.load(f);
        f.instruction(&Instruction::I64LtU);
        self.emit_branch_if_to_target(miss, f);
        let prototype = self.emit_packed_hof_method(kind, &array, property, miss, f)?;
        s.emit_source_activation_admission_test(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        let callback = body.prepare(self, f)?;
        // A callback and the native operation have opaque caller identities.
        // This barrier also covers slow HasProperty/Get after a mutation.
        let previous = s
            .reserve_gc_local(f)
            .initialize(s.load_active_source_function(f), f);
        // Legacy caller reflection exposes neither native functions nor
        // arrows. Publish its hidden (null) result without materializing either.
        let hidden = s
            .reserve_gc_local::<FunctionObject, Nullable>(f)
            .initialize_null(s, f);
        s.replace_active_source_function(&hidden, f);
        hidden.clear(f);
        let cleanup = self.open_frame(ControlFrameKind::Block, f);
        self.throw_handler_stack.push(cleanup);
        let iterator_length = s.reserve_i32_local(f);
        length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        iterator_length.store(f);
        let result =
            (kind != PackedHof::Find).then(|| PackedResult::new(kind, iterator_length, s, f));
        let edge = s
            .reserve_gc_local::<StoredValue, Nullable>(f)
            .initialize_null(s, f);
        let index = s.reserve_i32_local(f);
        index.set_constant(0, f);
        let element = s.reserve_value_local(f);
        let answer = s.reserve_value_local(f);
        if kind == PackedHof::Find {
            output.set_undefined(f);
        }
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        iterator_length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exit, f);
        let skip = self.open_frame(ControlFrameKind::Block, f);
        self.emit_packed_hof_read(
            kind, receiver, &array, &backing, index, &edge, &element, skip, f,
        )?;
        callback.emit(self, &element, index, &answer, f)?;
        match (&result, kind) {
            (None, PackedHof::Find) => {
                self.compile_truthy_tagged_i32(&answer, f)?;
                self.open_frame(ControlFrameKind::If, f);
                output.copy_from(&element, f);
                self.emit_branch_to_target(exit, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            (Some(result), PackedHof::Filter) => {
                self.compile_truthy_tagged_i32(&answer, f)?;
                self.open_frame(ControlFrameKind::If, f);
                result.append_filter(&edge, s, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            (Some(result), PackedHof::Map) => result.write_map(index, &answer, s, f),
            _ => unreachable!("only map and filter create a result array"),
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        if let Some(result) = &result {
            result.publish(self, kind, length, &prototype, output, f)?;
        }
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.replace_active_source_function(&previous, f);
        previous.clear(f);
        callback.clear(f);
        if let Some(result) = result {
            result.clear(s, f);
        }
        answer.clear(f);
        element.clear(f);
        s.release_i32_local(index, f);
        edge.clear(f);
        s.release_i32_local(iterator_length, f);
        prototype.clear(f);
        s.release_i64_local(length, f);
        backing.clear(f);
        array.clear(f);
        self.emit_propagate_current_throw_if_needed(f);
        Ok(())
    }

    fn emit_packed_hof_read(
        &mut self,
        kind: PackedHof,
        receiver: &ValueLocals,
        array: &GcLocal<ArrayObject>,
        backing: &GcLocal<PackedValueTable>,
        index: I32Local,
        edge: &GcLocal<StoredValue, Nullable>,
        element: &ValueLocals,
        skip: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let generic = self.open_frame(ControlFrameKind::Block, f);
        self.rarely_taken(generic, f);
        s.field(ArrayObjectSchema::VALUES).read(array, s, f);
        let _ = backing.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(generic, f);
        // Shrink and delete clear the corresponding slots even when the
        // backing stays the same. A present slot shadows any prototype index.
        let stored = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .read(backing, index, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(generic), f),
            f,
        );
        s.struct_type::<StoredValue>()
            .read_into(&stored, element, s, f);
        if kind == PackedHof::Filter {
            edge.replace(stored.load(s, f).nullable(), f);
        }
        stored.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let wide = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        wide.store(f);
        if kind != PackedHof::Find {
            self.emit_packed_hof_skip_absent(receiver, wide, skip, f)?;
        }
        let pending = s.reserve_completion(f);
        self.emit_typed_array_or_object_index_read_from_locals(receiver, wide, &pending, f)?;
        self.emit_propagate_pending_throw(&pending, &[], f);
        element.copy_from(pending.value(), f);
        if kind == PackedHof::Filter {
            edge.replace(
                s.struct_type::<StoredValue>()
                    .from_value(element, f)
                    .nullable(),
                f,
            );
        }
        pending.clear(f);
        s.release_i64_local(wide, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_packed_hof_skip_absent(
        &mut self,
        receiver: &ValueLocals,
        index: I64Local,
        skip: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        use crate::operations::PropertyKeyLocals;
        use crate::runtime_helpers::{IntegerDecimalStringArguments, ObjectHasPropertyArguments};
        let s = self.runtime_schema();
        let base = self.runtime_helper_base()?;
        let sign = s.reserve_i32_local(f);
        sign.set_constant(0, f);
        let slot = s.reserve_gc_local(f);
        let text = s
            .call_helper(IntegerDecimalStringArguments::new(index, sign), base, f)
            .bind(s, slot, f);
        let key = PropertyKeyLocals::from_string(s, &text, f);
        text.clear(f);
        s.release_i32_local(sign, f);
        let present = s.reserve_completion(f);
        s.call_helper(
            ObjectHasPropertyArguments::new(
                receiver,
                &key,
                self.current_environment(),
                self.current_program(),
            ),
            base,
            f,
        )
        .store(&present, f);
        key.clear(f);
        self.emit_propagate_pending_throw(&present, &[], f);
        present.value().scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        present.clear(f);
        self.emit_branch_if_to_target(skip, f);
        Ok(())
    }
}
