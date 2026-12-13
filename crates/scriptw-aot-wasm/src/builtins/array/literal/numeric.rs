//! Bounded fresh literals can install one complete packed Number backing.
use super::*;
use crate::gc_types::{NumberBitsI64Array, NumberPresenceU64Array};

/// Bounds both retained element roots and the additional source-body code.
/// Elisions keep their existing path and explicit absent-slot semantics.
pub(super) struct SmallDenseArrayLiteral<'a> {
    elements: &'a [TypedExpr],
}
impl<'a> SmallDenseArrayLiteral<'a> {
    pub(super) fn new(elements: &'a [TypedExpr]) -> Option<Self> {
        if !(1..=8).contains(&elements.len())
            || elements
                .iter()
                .any(|element| matches!(element.expr, ExprIr::ArrayHole))
        {
            return None;
        }
        Some(Self { elements })
    }

    fn length(&self) -> u32 {
        u32::try_from(self.elements.len()).expect("small literal length validated at admission")
    }

    fn capacity(&self) -> u32 {
        // Keep the existing packed-storage growth and snapshot invariant.
        self.length().next_power_of_two().max(4)
    }
}

fn is_statically_non_number(expr: &ExprIr) -> bool {
    matches!(
        expr,
        ExprIr::String(_)
            | ExprIr::Boolean(_)
            | ExprIr::Null
            | ExprIr::Undefined
            | ExprIr::BigInt(_)
            | ExprIr::ObjectLiteral(_)
            | ExprIr::ArrayLiteral(_)
            | ExprIr::FunctionValue(_)
            | ExprIr::RegExpLiteral { .. }
            | ExprIr::ClassDefinition(_)
            | ExprIr::Construct { .. }
    )
}

impl FunctionBuilder<'_> {
    pub(super) fn compile_small_dense_array_literal(
        &mut self,
        source: SmallDenseArrayLiteral<'_>,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let header = self.emit_fixed_array_literal_header(f)?;
        if source
            .elements
            .iter()
            .all(|element| matches!(element.expr, ExprIr::Number(_)))
        {
            let mut bits = Vec::with_capacity(source.elements.len());
            for element in source.elements {
                let payload = s.reserve_i64_local(f);
                self.compile_number_payload(element, payload, f)?;
                self.emit_propagate_current_throw_if_needed(f);
                bits.push(payload);
            }
            self.emit_dense_number_literal_backing(
                &header,
                source.length(),
                source.capacity(),
                bits.iter().copied(),
                output,
                f,
            );
            for payload in bits {
                s.release_i64_local(payload, f);
            }
            header.clear(f);
            return Ok(());
        }

        if self.compact_source_operations()
            || source
                .elements
                .iter()
                .any(|element| is_statically_non_number(&element.expr))
        {
            if self.compact_source_operations() {
                let mut packed = Vec::with_capacity(source.elements.len());
                for element in source.elements {
                    let slot = s.reserve_eqref_local(f);
                    self.emit_compile_expr_to_packed_eq(element, &slot, f)?;
                    packed.push(slot);
                }
                let values = s.reserve_gc_local(f).initialize(
                    s.array_type::<crate::gc_types::PackedValueTable>()
                        .fixed(packed.iter().map(GcOperand::eq_reference), f),
                    f,
                );
                for slot in packed.into_iter().rev() {
                    slot.release(f);
                }
                let length_local = s.reserve_i64_local(f);
                length_local.set_constant(i64::from(source.length()), f);
                let array = s.reserve_gc_local(f).initialize(
                    s.struct_type::<ArrayObject>().with_packed_values_storage(
                        &header,
                        length_local,
                        true,
                        &values,
                        s,
                        f,
                    ),
                    f,
                );
                s.release_i64_local(length_local, f);
                values.clear(f);
                header.clear(f);
                output.set_reference(&array, s, f);
                array.clear(f);
                return Ok(());
            }
            let mut literal = FreshArrayLiteral::empty(&header, source.length(), self, f);
            header.clear(f);
            let value = s.reserve_value_local(f);
            for (ordinal, element) in source.elements.iter().enumerate() {
                self.compile_expr_to_value(element, &value, f)?;
                self.emit_propagate_current_throw_if_needed(f);
                let ordinal =
                    u32::try_from(ordinal).expect("small literal ordinal validated at admission");
                literal.publish_element(ordinal, &value, self, f)?;
            }
            value.clear(f);
            literal.finish(output, self, f);
            return Ok(());
        }

        let mut values = Vec::with_capacity(source.elements.len());
        for element in source.elements {
            let value = s.reserve_value_local(f);
            self.compile_expr_to_value(element, &value, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            values.push(value);
        }
        // Default definitions on this private Array call no user code.
        // Root the evaluated values until either representation consumes them.
        for (ordinal, value) in values.iter().enumerate() {
            value.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
            f.instruction(&Instruction::I32Eq);
            if ordinal != 0 {
                f.instruction(&Instruction::I32And);
            }
        }
        self.open_frame(ControlFrameKind::If, f);
        self.emit_dense_number_literal_backing(
            &header,
            source.length(),
            source.capacity(),
            values.iter().map(ValueLocals::scalar),
            output,
            f,
        );
        f.instruction(&Instruction::Else);
        let mut literal = FreshArrayLiteral::empty(&header, source.length(), self, f);
        for (ordinal, value) in values.iter().enumerate() {
            let ordinal =
                u32::try_from(ordinal).expect("small literal ordinal validated at admission");
            literal.publish_element(ordinal, value, self, f)?;
        }
        literal.finish(output, self, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        header.clear(f);
        for value in values {
            value.clear(f);
        }
        Ok(())
    }

    pub(crate) fn emit_packed_number_pair(
        &mut self,
        bits: [I64Local; 2],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let header = self.emit_fixed_array_literal_header(f)?;
        self.emit_dense_number_literal_backing(&header, 2, 4, bits, output, f);
        header.clear(f);
        Ok(())
    }

    fn emit_dense_number_literal_backing(
        &self,
        header: &GcLocal<OrdinaryObject>,
        length: u32,
        capacity: u32,
        bits: impl IntoIterator<Item = I64Local>,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let numbers = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberBitsI64Array>().fixed(
                bits.into_iter()
                    .map(GcOperand::i64_local)
                    .chain((length..capacity).map(|_| GcOperand::i64(0))),
                f,
            ),
            f,
        );
        let presence = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberPresenceU64Array>()
                .fixed([GcOperand::i64((1_i64 << length) - 1)], f),
            f,
        );
        let length_local = s.reserve_i64_local(f);
        length_local.set_constant(i64::from(length), f);
        let array = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayObject>().with_packed_index_storage(
                header,
                length_local,
                true,
                Some((numbers, presence)),
                s,
                f,
            ),
            f,
        );
        s.release_i64_local(length_local, f);
        output.set_reference(&array, s, f);
        array.clear(f);
    }
}
