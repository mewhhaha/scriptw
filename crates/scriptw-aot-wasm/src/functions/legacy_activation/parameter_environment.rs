//! An activation can borrow a parameter record until reflection exposes its cells.

use super::*;
use crate::gc_types::{
    BindingCell, BindingCellSchema, BindingCellTable, DeclarativeEnvironmentSchema, Environment,
    EnvironmentSchema, GcIndex, RealmRecord,
};

use crate::runtime_helpers::{
    HelperParameters, LegacyParameterEnvironmentAllocateArguments,
    LegacyParameterEnvironmentAllocateParameters, RuntimeHelperFunctionBase, RuntimeHelperId,
};
use LegacyActivationFrameSchema as Frame;

/// All slots of the validated record are writable simple formals.
#[derive(Clone, Copy)]
pub(crate) struct ReusableParameterSlots(u32);

impl ReusableParameterSlots {
    pub(super) const fn count(self) -> u32 {
        self.0
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn reusable_mapped_parameter_slots(&self) -> Option<ReusableParameterSlots> {
        if self.has_eval_environment()
            || self.body.lexical_environment.is_some()
            || self.direct_eval_execution_context_local().is_some()
        {
            return None;
        }
        self.function_arguments_protocol
            .reusable_mapped_parameter_count(self.params, self.owned_env_bindings, self.body)
            .map(ReusableParameterSlots)
    }

    pub(crate) fn compile_legacy_parameter_environment_allocate_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::LegacyParameterEnvironmentAllocate);
        let parameters =
            self.helper_parameters::<LegacyParameterEnvironmentAllocateParameters>(&mut f);
        let s = self.runtime_schema();
        let undefined = s.reserve_value_local(&mut f);
        undefined.set_undefined(&mut f);
        let cells = std::array::from_fn::<_, 8, _>(|_| {
            self.emit_allocate_environment_cell(&undefined, false, true, true, &mut f)
        });
        let table = s.reserve_gc_local(&mut f).initialize(
            s.array_type::<BindingCellTable>().fixed(
                cells.iter().map(|cell| GcOperand::reference(cell, s)),
                &mut f,
            ),
            &mut f,
        );
        for cell in cells.into_iter().rev() {
            cell.clear(&mut f);
        }
        undefined.clear(&mut f);
        let parent = s.reserve_gc_local(&mut f).initialize_null(s, &mut f);
        let environment =
            self.emit_initialize_named_environment_header(&parent, &table, None, &mut f)?;
        environment.load(s, &mut f);
        environment.clear(&mut f);
        parent.clear(&mut f);
        table.clear(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// First borrow and observation both install a fresh, empty record.
    fn emit_replenish_mapped_parameter_environment(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        base: RuntimeHelperFunctionBase,
        f: &mut Function,
    ) -> GcLocal<Environment> {
        let s = self.runtime_schema();
        let result = s.call_helper(LegacyParameterEnvironmentAllocateArguments::new(), base, f);
        let environment = s
            .reserve_gc_local(f)
            .initialize(s.helper_reference_on_stack(result), f);
        s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT).write(
            frame,
            GcOperand::nullable_reference(&environment, s),
            s,
            f,
        );
        environment
    }

    pub(super) fn emit_borrow_mapped_parameter_environment_for_frame(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        parent: &GcLocal<Environment, Nullable>,
        base: RuntimeHelperFunctionBase,
        f: &mut Function,
    ) -> GcLocal<Environment> {
        let s = self.runtime_schema();
        let spare = s.reserve_gc_local(f).initialize(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(frame, s, f)
                .reference(),
            f,
        );
        let environment = s.reserve_gc_local(f).initialize(
            spare.non_null_or_else(s, f, |f| {
                f.rarely_reached();
                let fresh = self.emit_replenish_mapped_parameter_environment(frame, base, f);
                let reference = fresh.load(s, f);
                fresh.clear(f);
                reference
            }),
            f,
        );
        spare.clear(f);
        s.field(EnvironmentSchema::PARENT).write(
            &environment,
            GcOperand::reference(parent, s),
            s,
            f,
        );
        let realm = s
            .reserve_gc_local::<RealmRecord, Nullable>(f)
            .initialize_null(s, f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let present = parent.non_null_or_branch(f.label_depth(), f);
        realm.replace(
            s.field(EnvironmentSchema::DEFINING_REALM)
                .read_top(present, f)
                .reference(),
            f,
        );
        f.instruction(&Instruction::End);
        s.field(EnvironmentSchema::DEFINING_REALM).write(
            &environment,
            GcOperand::reference(&realm, s),
            s,
            f,
        );
        realm.clear(f);
        environment
    }

    pub(crate) fn emit_borrow_mapped_parameter_environment(
        &mut self,
        slots: ReusableParameterSlots,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        // When `emit_enter_source_activation` already borrowed the mapped
        // parameter environment through `LegacyActivationEnterMapped`, nothing
        // further is needed here.
        if self
            .source_activation
            .as_ref()
            .is_some_and(|owner| owner.reusable_parameters.is_some())
        {
            return Ok(());
        }
        let s = self.runtime_schema();
        self.source_activation
            .as_mut()
            .expect("admitted source activation")
            .reusable_parameters = Some(slots);
        let frame = self
            .source_activation
            .as_ref()
            .and_then(|owner| owner.reflection.as_ref())
            .expect("mapped activation owns a legacy slot");
        let base = self.runtime_helper_base()?;
        let environment = self.emit_borrow_mapped_parameter_environment_for_frame(
            frame,
            self.current_environment(),
            base,
            f,
        );
        self.replace_current_environment(environment.load(s, f).nullable(), f);
        environment.clear(f);
        Ok(())
    }

    pub(super) fn emit_return_mapped_parameter_environment(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        slots: ReusableParameterSlots,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // Observation installs a distinct replacement. Never clear the
        // departing activation's original cells after they can escape.
        let environment = s.reserve_gc_local(f).initialize(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(frame, s, f)
                .reference(),
            f,
        );
        s.field(EnvironmentSchema::PARENT)
            .write(&environment, GcOperand::null(s), s, f);
        s.field(EnvironmentSchema::DEFINING_REALM)
            .write(&environment, GcOperand::null(s), s, f);
        let declarative = s.reserve_gc_local(f).initialize(
            s.field(EnvironmentSchema::DECLARATIVE)
                .read(&environment, s, f)
                .reference(),
            f,
        );
        let cells = s.reserve_gc_local(f).initialize(
            s.field(DeclarativeEnvironmentSchema::CELLS)
                .read(&declarative, s, f)
                .reference(),
            f,
        );
        declarative.clear(f);
        environment.clear(f);
        let undef = s.reserve_eqref_local(f);
        let _ = s.packed_undefined(f);
        undef.store(f);
        for slot in 0..slots.0 {
            let cell = s.reserve_gc_local::<BindingCell, _>(f).initialize(
                s.array_type::<BindingCellTable>()
                    .read(&cells, GcIndex::Constant(slot), s, f)
                    .reference(),
                f,
            );
            s.field(BindingCellSchema::VALUE)
                .write(&cell, GcOperand::eq_reference(&undef), s, f);
            s.field(BindingCellSchema::INITIALIZED)
                .write(&cell, GcOperand::boolean(false), s, f);
            cell.clear(f);
        }
        undef.release(f);
        cells.clear(f);
    }

    pub(super) fn emit_take_legacy_parameter_environment(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        mapped: crate::gc_types::I64Local,
        f: &mut Function,
    ) -> Result<GcLocal<Environment, Nullable>, EmitError> {
        let s = self.runtime_schema();
        let actual = s
            .reserve_gc_local(f)
            .initialize(s.field(Frame::ENVIRONMENT).read(frame, s, f).reference(), f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        mapped.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.branch_if_to_label(done);
        actual.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        f.branch_if_to_label(done);
        // A nonempty map with no separate environment borrows this depth's
        // record. Keep it alive while installing the spare before publication.
        actual.replace(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(frame, s, f)
                .reference(),
            f,
        );
        self.emit_replenish_mapped_parameter_environment(frame, self.runtime_helper_base()?, f)
            .clear(f);
        f.instruction(&Instruction::End);
        Ok(actual)
    }
}
