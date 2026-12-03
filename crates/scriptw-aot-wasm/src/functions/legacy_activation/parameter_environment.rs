//! An activation can borrow a parameter record until reflection exposes its cells.

use super::*;
use crate::gc_types::{
    BindingCell, BindingCellSchema, BindingCellTable, DeclarativeEnvironmentSchema,
    EnvironmentSchema, GcIndex, RealmRecord,
};

use LegacyActivationFrameSchema as Frame;

/// All slots of the validated record are writable simple formals.
#[derive(Clone, Copy)]
pub(crate) struct ReusableParameterSlots(u32);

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

    /// The same producer is used by R bootstrap and by the cold detachment
    /// path. The replacement has no edges into the departing activation.
    pub(crate) fn emit_replenish_mapped_parameter_environment(
        &mut self,
        frame: &GcLocal<LegacyActivationFrame>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let undefined = s.reserve_value_local(f);
        undefined.set_undefined(f);
        let cells = std::array::from_fn::<_, 8, _>(|_| {
            self.emit_allocate_environment_cell(&undefined, false, true, true, f)
        });
        let table = s.reserve_gc_local(f).initialize(
            s.array_type::<BindingCellTable>()
                .fixed(cells.iter().map(|cell| GcOperand::reference(cell, s)), f),
            f,
        );
        for cell in cells.into_iter().rev() {
            cell.clear(f);
        }
        undefined.clear(f);
        let parent = s.reserve_gc_local(f).initialize_null(s, f);
        let environment =
            self.emit_initialize_named_environment_header(&parent, &table, None, f)?;
        s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT).write(
            frame,
            GcOperand::nullable_reference(&environment, s),
            s,
            f,
        );
        environment.clear(f);
        parent.clear(f);
        table.clear(f);
        Ok(())
    }

    pub(crate) fn emit_borrow_mapped_parameter_environment(
        &mut self,
        slots: ReusableParameterSlots,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let owner = self
            .source_activation
            .as_mut()
            .expect("admitted source activation");
        owner.reusable_parameters = Some(slots);
        let frame = owner
            .reflection
            .as_ref()
            .expect("mapped activation owns a legacy slot");
        let environment = s.reserve_gc_local(f).initialize(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(frame, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        let parent = self.current_environment();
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
        self.replace_current_environment(environment.load(s, f).nullable(), f);
        realm.clear(f);
        environment.clear(f);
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
        for slot in 0..slots.0 {
            let cell = s.reserve_gc_local::<BindingCell, _>(f).initialize(
                s.array_type::<BindingCellTable>()
                    .read(&cells, GcIndex::Constant(slot), s, f)
                    .reference(),
                f,
            );
            s.field(BindingCellSchema::VALUE_REFERENCE)
                .write(&cell, GcOperand::null_eq(), s, f);
            s.field(BindingCellSchema::INITIALIZED)
                .write(&cell, GcOperand::boolean(false), s, f);
            cell.clear(f);
        }
        cells.clear(f);
    }

    pub(super) fn emit_detach_observed_parameter_environment(
        &mut self,
        frame: &GcLocal<LegacyActivationFrame>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let actual = s
            .reserve_gc_local(f)
            .initialize(s.field(Frame::ENVIRONMENT).read(frame, s, f).reference(), f);
        let spare = s.reserve_gc_local(f).initialize(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(frame, s, f)
                .reference(),
            f,
        );
        actual.load(s, f);
        spare.load(s, f);
        f.instruction(&Instruction::RefEq);
        spare.clear(f);
        actual.clear(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_replenish_mapped_parameter_environment(frame, f)?;
        f.instruction(&Instruction::End);
        Ok(())
    }
}
