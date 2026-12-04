//! An inlined arrow's names still denote the cells in its defining environment.
//! Its single nested callback may also capture one projected parameter.
use super::*;
use crate::emit::LocalBindingId;
use crate::gc_types::{BindingCellTable, Environment, GcOperand, Nullable};

fn nested_parameter_name(child: &FunctionId) -> String {
    format!("\0hof.parameter.{child}")
}

fn nested_parameter(builder: &FunctionBuilder<'_>, child: &FunctionId) -> Option<LocalBindingId> {
    builder.private_local_binding(&nested_parameter_name(child))
}

pub(super) fn bind_captures(builder: &mut FunctionBuilder<'_>, plan: &PackedHofArrowPlan) {
    let parameter = nested_parameter(builder, &plan.id);
    let scope = builder
        .binding_scopes
        .last_mut()
        .expect("inline arrow scope");
    for capture in &plan.captures {
        // On the ordinary path creating this arrow captured exactly the
        // current environment. Its own parameter record, if any, would add a
        // hop on entry. The plan projects that record into Wasm locals.
        let storage = match parameter {
            Some(id) => BindingStorage::Local(id),
            None => BindingStorage::EnvSlot {
                slot: capture.slot,
                hops: capture.hops - u32::from(!plan.owned.is_empty()),
            },
        };
        scope.insert(capture.name.clone(), storage);
    }
}

pub(super) fn bind_nested_parent(builder: &mut FunctionBuilder<'_>, plan: &PackedHofArrowPlan) {
    if let (Some(child), [parameter]) = (&plan.nested, plan.owned.as_slice()) {
        let local = builder
            .private_local_binding(&parameter.name)
            .expect("projected parameter was just bound");
        // The literal identity distinguishes this projection from a real
        // activation of the very same arrow and from shadowing source names.
        builder
            .binding_scopes
            .last_mut()
            .expect("inline arrow scope")
            .insert(nested_parameter_name(child), BindingStorage::Local(local));
    }
}

impl FunctionBuilder<'_> {
    pub(in crate::functions) fn has_virtual_hof_parent(&self, id: &FunctionId) -> bool {
        nested_parameter(self, id).is_some()
    }

    /// The getter can replace the method with code that retains its callback.
    /// Create the real captured record only after that Get has completed.
    pub(in crate::functions) fn emit_virtual_hof_miss_from_locals(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        let [TypedExpr {
            expr: ExprIr::FunctionValue(id),
            ..
        }] = arguments
        else {
            return Ok(false);
        };
        let Some(parameter) = nested_parameter(self, id) else {
            return Ok(false);
        };
        let meta = self.functions.get(id).expect("planned nested callback");
        let s = self.runtime_schema();
        let parent = s
            .reserve_gc_local::<Environment, Nullable>(f)
            .initialize(self.current_environment().load(s, f), f);
        let value = s.reserve_value_local(f);
        value.copy_from(self.local_binding(parameter).value(), f);
        let cell = self.emit_allocate_environment_cell(&value, true, true, true, f);
        let cells = s.reserve_gc_local(f).initialize(
            s.array_type::<BindingCellTable>()
                .fixed([GcOperand::reference(&cell, s)], f),
            f,
        );
        cell.clear(f);
        let record = self.emit_initialize_named_environment_header(&parent, &cells, None, f)?;
        cells.clear(f);
        self.replace_current_environment(record.load(s, f).nullable(), f);
        let callable = s
            .reserve_gc_local(f)
            .initialize(self.emit_function_value_payload(meta, f)?, f);
        self.replace_current_environment(parent.load(s, f), f);
        record.clear(f);
        parent.clear(f);
        value.set_reference(&callable, s, f);
        callable.clear(f);
        let list = self.emit_pre_evaluated_arg_vector(&[&value], f);
        value.clear(f);
        self.emit_indirect_call_with_argv_to_value(
            callee,
            receiver,
            &list,
            &CallContinuation::Continue,
            output,
            f,
        )?;
        list.clear(f);
        Ok(true)
    }
}
