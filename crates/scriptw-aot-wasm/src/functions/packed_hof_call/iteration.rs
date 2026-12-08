//! A dense source and a private intrinsic result. A mutation during the
//! callback changes only how the next source index is read.
use super::callback::CallbackInputs;
use super::{HofCallbackPlan, PackedHof};
use crate::data::RNamedDataProperty;
use crate::functions::*;
use crate::gc_types::{
    pack_value_to_eqref, unpack_eqref_into_value, ArrayObject, ArrayObjectSchema, EqRefLocal,
    FunctionObject, GcLocal, I32Local, I64Local, Nullable, PackedValueTable, ScalarValue,
    ValueLocals,
};
mod guards;
mod result;
use result::PackedResult;

pub(super) enum PackedHofMethodGuard<'a> {
    /// No user JS has run yet; prove `Get(receiver, name)` is the untouched
    /// intrinsic method on `%Array.prototype%` (and species for Filter/Map).
    DeferredGet(RNamedDataProperty),
    /// `callee` and any side-effecting second argument were already evaluated
    /// in JS order; prove `callee` is the current Realm's intrinsic builtin
    /// (and species for Filter/Map using `property` to verify `%Array.prototype%`).
    PreEvaluated {
        callee: &'a ValueLocals,
        property: RNamedDataProperty,
    },
}

pub(super) enum ReduceInitialValue<'a> {
    /// 1-arg `reduce(cb)`: initialize accumulator from `backing[0]` and start
    /// at index 1; branch to `miss` when `length == 0`.
    FirstElement,
    /// 2-arg `reduce(cb, literal)` on the deferred-Get path: evaluate the pure
    /// literal after guards pass and start at index 0.
    DeferredLiteral(&'a TypedExpr),
    /// 2-arg `reduce(cb, expr)` on the pre-evaluated path: copy the evaluated
    /// local into accumulator and start at index 0.
    PreEvaluated(&'a ValueLocals),
}

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_packed_hof_iteration(
        &mut self,
        kind: PackedHof,
        method_guard: PackedHofMethodGuard<'_>,
        receiver: &ValueLocals,
        body: &HofCallbackPlan,
        initial_value: Option<ReduceInitialValue<'_>>,
        output: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        if let PackedHofMethodGuard::PreEvaluated { callee, .. } = method_guard {
            self.emit_packed_hof_pre_evaluated_callee(kind, callee, miss, f);
        }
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
        if matches!(
            (kind, &initial_value),
            (PackedHof::Reduce, Some(ReduceInitialValue::FirstElement))
        ) {
            // 1-arg reduce on an empty array throws %TypeError% in the method's Realm.
            length.load(f);
            f.instruction(&Instruction::I64Eqz);
            self.emit_branch_if_to_target(miss, f);
        }
        let prototype = match method_guard {
            PackedHofMethodGuard::DeferredGet(property) => {
                self.emit_packed_hof_method(kind, &array, property, miss, f)?
            }
            PackedHofMethodGuard::PreEvaluated { property, .. } => {
                if kind.allocates_result_array() {
                    self.emit_packed_hof_method(kind, &array, property, miss, f)?
                } else {
                    None
                }
            }
        };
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
        f.instruction(&Instruction::Block(BlockType::Empty));
        let unwind_done = f.label_depth();
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        f.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
        ));
        let cleanup = self.open_frame(ControlFrameKind::Block, f);
        self.throw_handler_stack.push(cleanup);
        let cleanup_js_catch = self.open_js_throw_catch_region(cleanup, f);
        let iterator_length = s.reserve_i32_local(f);
        length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        iterator_length.store(f);
        let result = kind
            .allocates_result_array()
            .then(|| PackedResult::new(kind, iterator_length, s, f));
        let edge = (kind == PackedHof::Filter).then(|| s.reserve_eqref_local(f));
        let index = s.reserve_i32_local(f);
        let element = s.reserve_value_local(f);
        let answer = (kind != PackedHof::Reduce).then(|| s.reserve_value_local(f));
        let accumulator = match (kind, initial_value) {
            (PackedHof::Reduce, Some(initial)) => {
                let acc = s.reserve_value_local(f);
                match initial {
                    ReduceInitialValue::DeferredLiteral(expr) => {
                        self.compile_expr_to_value(expr, &acc, f)?;
                        index.set_constant(0, f);
                    }
                    ReduceInitialValue::PreEvaluated(value) => {
                        acc.copy_from(value, f);
                        index.set_constant(0, f);
                    }
                    ReduceInitialValue::FirstElement => {
                        // COUNT == LENGTH > 0 and backing.len >= LENGTH prove
                        // backing[0] is present before any callback runs.
                        index.set_constant(0, f);
                        let first = s.reserve_eqref_local(f);
                        s.array_type::<PackedValueTable>()
                            .read(&backing, index, s, f)
                            .store_eq(&first, f);
                        self.emit_unpack_eqref_fast_into_value(&first, &acc, f);
                        first.release(f);
                        index.set_constant(1, f);
                    }
                }
                Some(acc)
            }
            (PackedHof::Reduce, None) => unreachable!("reduce requires an initial value mode"),
            (_, None) => {
                index.set_constant(0, f);
                None
            }
            (_, Some(_)) => unreachable!("only reduce accepts an initial value"),
        };
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let exhausted = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        iterator_length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exhausted, f);
        let skip = self.open_frame(ControlFrameKind::Block, f);
        self.emit_packed_hof_read(
            kind,
            receiver,
            &array,
            &backing,
            index,
            edge.as_ref(),
            &element,
            skip,
            f,
        )?;
        match (&result, &accumulator, &answer, kind) {
            (None, Some(accumulator), None, PackedHof::Reduce) => {
                callback.emit(
                    self,
                    CallbackInputs::Reduce {
                        accumulator,
                        element: &element,
                        index,
                        receiver,
                    },
                    accumulator,
                    f,
                )?;
            }
            (_, None, Some(answer), _) => {
                callback.emit(
                    self,
                    CallbackInputs::Element {
                        element: &element,
                        index,
                        receiver,
                    },
                    answer,
                    f,
                )?;
                match (&result, kind) {
                    (None, PackedHof::Find) => {
                        self.compile_truthy_tagged_i32(answer, f)?;
                        self.open_frame(ControlFrameKind::If, f);
                        output.copy_from(&element, f);
                        self.emit_branch_to_target(exit, f);
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    (Some(result), PackedHof::Filter) => {
                        self.compile_truthy_tagged_i32(answer, f)?;
                        self.open_frame(ControlFrameKind::If, f);
                        result.append_filter(
                            edge.as_ref().expect("filter tracks stored element edge"),
                            s,
                            f,
                        );
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    (Some(result), PackedHof::Map) => result.write_map(self, index, answer, s, f),
                    (None, PackedHof::ForEach) => {}
                    (None, PackedHof::Some) => {
                        self.compile_truthy_tagged_i32(answer, f)?;
                        self.open_frame(ControlFrameKind::If, f);
                        output.set_scalar(ScalarValue::Boolean(true), f);
                        self.emit_branch_to_target(exit, f);
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    (None, PackedHof::Every) => {
                        self.compile_truthy_tagged_i32(answer, f)?;
                        f.instruction(&Instruction::I32Eqz);
                        self.open_frame(ControlFrameKind::If, f);
                        output.set_scalar(ScalarValue::Boolean(false), f);
                        self.emit_branch_to_target(exit, f);
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    _ => unreachable!("only map and filter create a result array"),
                }
            }
            _ => unreachable!("accumulator belongs exclusively to reduce"),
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
        match (&result, &accumulator, kind) {
            (Some(result), None, PackedHof::Filter | PackedHof::Map) => {
                result.publish(
                    self,
                    kind,
                    length,
                    prototype
                        .as_ref()
                        .expect("result array requires canonical prototype"),
                    output,
                    f,
                )?;
            }
            (None, None, PackedHof::Find | PackedHof::ForEach) => {
                output.set_undefined(f);
            }
            (None, None, PackedHof::Some) => {
                output.set_scalar(ScalarValue::Boolean(false), f);
            }
            (None, None, PackedHof::Every) => {
                output.set_scalar(ScalarValue::Boolean(true), f);
            }
            (None, Some(accumulator), PackedHof::Reduce) => {
                output.copy_from(accumulator, f);
            }
            _ => unreachable!("packed HOF completion state must match its kind"),
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.close_js_throw_catch_region(cleanup_js_catch, f);
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End); // try_table
        f.branch_to_label(unwind_done);
        f.instruction(&Instruction::End); // $unwind (result exnref)
        f.rarely_reached();
        s.replace_active_source_function(&previous, f);
        f.instruction(&Instruction::ThrowRef);
        f.instruction(&Instruction::End); // $unwind_done
        s.replace_active_source_function(&previous, f);
        previous.clear(f);
        callback.clear(f);
        if let Some(result) = result {
            result.clear(s, f);
        }
        if let Some(accumulator) = accumulator {
            accumulator.clear(f);
        }
        if let Some(answer) = answer {
            answer.clear(f);
        }
        element.clear(f);
        s.release_i32_local(index, f);
        if let Some(edge) = edge {
            edge.release(f);
        }
        s.release_i32_local(iterator_length, f);
        if let Some(prototype) = prototype {
            prototype.clear(f);
        }
        s.release_i64_local(length, f);
        backing.clear(f);
        array.clear(f);
        self.emit_propagate_current_throw_if_needed(f);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_packed_hof_read(
        &mut self,
        kind: PackedHof,
        receiver: &ValueLocals,
        array: &GcLocal<ArrayObject>,
        backing: &GcLocal<PackedValueTable>,
        index: I32Local,
        edge: Option<&EqRefLocal>,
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
        let packed = s.reserve_eqref_local(f);
        s.array_type::<PackedValueTable>()
            .read(backing, index, s, f)
            .store_eq(&packed, f);
        packed.non_null_or_branch(self.local_branch_label(generic), f);
        self.emit_unpack_eqref_fast_into_value(&packed, element, f);
        if let Some(edge) = edge {
            edge.copy_from(&packed, f);
        }
        packed.release(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let wide = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        wide.store(f);
        if kind.skips_absent_elements() {
            self.emit_packed_hof_skip_absent(receiver, wide, skip, f)?;
        }
        let pending = s.reserve_completion(f);
        self.emit_typed_array_or_object_index_read_from_locals(receiver, wide, &pending, f)?;
        self.emit_propagate_pending_throw(&pending, &[], f);
        element.copy_from(pending.value(), f);
        if let Some(edge) = edge {
            self.emit_pack_value_to_eqref(element, edge, f);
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
