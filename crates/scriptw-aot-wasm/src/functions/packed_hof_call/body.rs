//! A literal arrow whose result can use the enclosing emitter's live bindings.
use super::super::*;
use crate::gc_types::{I32Local, SourceDepthOverflow, ValueLocals};
use scriptw_ir::{SmallInlineBodyIr, SmallInlineEffects};

mod expression;

pub(super) struct PackedHofBody(SmallInlineBodyIr);

impl PackedHofBody {
    pub(super) fn from_small_source(meta: &WasmFunctionMeta) -> Option<Self> {
        if meta.protocol() != FunctionProtocolIr::Arrow || meta.template_source.is_some() {
            return None;
        }
        let source = meta.constant_leaf.as_ref()?.small_source()?;
        if !(1..=2).contains(&source.parameters().len()) || !source.initializations().is_empty() {
            return None;
        }
        // The small-body plan retains no capture addresses. Only parameter
        // reads and temporaries materialized by the expression itself qualify.
        let mut names = source.parameters().iter().map(String::as_str).collect();
        expression::uses_only_bindings(source.result(), &mut names).then(|| Self(source.clone()))
    }

    pub(super) fn can_inline(&self, builder: &FunctionBuilder<'_>) -> bool {
        self.0.effects() == SmallInlineEffects::Closed
            || builder.return_abi() == crate::emit::ReturnAbi::MultiValue
    }

    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        element: &ValueLocals,
        index: I32Local,
        result: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = builder.runtime_schema();
        // The loop's native caller barrier already hides this arrow from
        // legacy reflection. Only the callback contributes source depth.
        let depth = if self.0.effects() == SmallInlineEffects::StrictActivation {
            Some(s.enter_source_activation_depth(f, |f| {
                let realm = builder.load_current_realm(f);
                let tail =
                    s.return_call_source_depth_overflow(&realm, builder.runtime_helper_base()?, f);
                realm.clear(f);
                Ok::<_, EmitError>(SourceDepthOverflow::ProgramHelper(tail))
            })?)
        } else {
            None
        };
        builder.push_scope();
        let element_binding = builder
            .retain_expression_operand(&self.0.parameters()[0], element, f)
            .1;
        let index_binding = self.0.parameters().get(1).map(|name| {
            let value = s.reserve_value_local(f);
            index.load(f);
            f.instruction(&Instruction::F64ConvertI32U);
            f.instruction(&Instruction::I64ReinterpretF64);
            value.scalar().store(f);
            value.set_number(value.scalar(), f);
            let binding = builder.retain_expression_operand(name, &value, f).1;
            value.clear(f);
            binding
        });
        if depth.is_some() {
            let cleanup = builder.open_frame(ControlFrameKind::Block, f);
            builder.throw_handler_stack.push(cleanup);
        }
        builder.compile_expr_to_value(self.0.result(), result, f)?;
        if depth.is_some() {
            builder.throw_handler_stack.pop();
            builder.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        builder.pop_scope();
        if let Some(binding) = index_binding {
            builder.release_local_binding(binding, f);
        }
        builder.release_local_binding(element_binding, f);
        if let Some(depth) = depth {
            depth.restore(f);
            depth.clear(f);
            builder.emit_propagate_current_throw_if_needed(f);
        }
        Ok(())
    }
}
