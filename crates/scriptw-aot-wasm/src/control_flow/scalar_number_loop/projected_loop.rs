//! A complete row projection can enclose a second closed induction.
use super::*;
use packed_dispatch::{emit_guarded_integer, EXACT_ACCUMULATION_LIMIT};
use std::cell::RefCell;

thread_local! {
    static SOURCE_FALLBACKS: RefCell<Vec<*const StatementIr>> = const { RefCell::new(Vec::new()) };
}

/// compile_for owns the source fallback. Suppress scalar re-admission of its
/// exact inner statement while compiling that fallback, including on errors.
/// The IR address is an identity only and is never dereferenced.
pub(super) struct NestedSourceFallback(*const StatementIr);

impl NestedSourceFallback {
    pub(super) fn contains(body: &StatementIr) -> bool {
        SOURCE_FALLBACKS.with(|stack| stack.borrow().contains(&std::ptr::from_ref(body)))
    }

    fn enter(body: *const StatementIr) -> Self {
        SOURCE_FALLBACKS.with(|stack| stack.borrow_mut().push(body));
        Self(body)
    }
}

impl Drop for NestedSourceFallback {
    fn drop(&mut self) {
        SOURCE_FALLBACKS.with(|stack| assert_eq!(stack.borrow_mut().pop(), Some(self.0)));
    }
}

pub(super) struct ProjectedLoop {
    inner: MaskedTrip,
    outer: Option<(MaskedTrip, *const StatementIr)>,
    integer_sum: Option<CallAccumulator>,
    integer_temporaries: Vec<Option<IntegerRange>>,
}

impl ProjectedLoop {
    pub(super) fn nested(
        builder: &FunctionBuilder<'_>,
        init: Option<&ForInitIr>,
        test: Option<&TypedExpr>,
        update: Option<&TypedExpr>,
        body: &StatementIr,
    ) -> Option<ScalarNumberLoop> {
        if builder.observes_statement_completion_value() {
            return None;
        }
        let outer = MaskedTrip::of(builder, init, test?, update)?;
        let inner = match body {
            StatementIr::Block(block) if block.lexical_environment.is_none() => {
                let [inner] = block.statements.as_slice() else {
                    return None;
                };
                inner
            }
            _ => body,
        };
        let StatementIr::For {
            init,
            test: Some(test),
            update,
            body,
            lexical_environment: None,
        } = inner
        else {
            return None;
        };
        // The only intervening operations are private induction writes.
        // Literal positive trip counts prove the first body is reachable
        // without looking at any receiver or captured cell.
        let trip = MaskedTrip::of(builder, init.as_ref(), test, update.as_ref())?;
        let mut plan = ScalarNumberLoop::new_single(
            builder,
            init.as_ref(),
            Some(test),
            update.as_ref(),
            body,
        )?;
        let Some(RegionInvariant::ArrayReads(array)) = &plan.invariant else {
            return None;
        };
        if !array.has_complete_projection()
            || plan
                .bindings
                .iter()
                .any(|binding| binding.id == outer.counter)
            || array.uses_local_input(outer.counter)
            || plan.calls.uses_local_target(outer.counter)
        {
            return None;
        }
        // The inner proof excludes all object writes and arbitrary calls.
        // Authenticated callees can only write Number cells, so they cannot
        // replace any guarded row array, target array, or callable.
        plan.set_projected(trip, Some((outer, std::ptr::from_ref(body.as_ref()))));
        Some(plan)
    }

    pub(super) fn inner_reset(&self) -> Option<&MaskedTrip> {
        self.outer.as_ref().map(|_| &self.inner)
    }

    pub(super) fn source_fallback(&self) -> Option<NestedSourceFallback> {
        self.outer
            .as_ref()
            .map(|(_, body)| NestedSourceFallback::enter(*body))
    }

    pub(super) fn has_integer_rows(&self) -> bool {
        self.integer_sum.is_some()
    }

    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        plan: &ScalarNumberLoop,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        let finished = self.integer_sum.as_ref().map(|plan_sum| {
            let finished = builder.open_frame(ControlFrameKind::Block, function);
            let decline = builder.open_frame(ControlFrameKind::Block, function);
            locals
                .array()
                .require_integer_rows(decline, builder, function);
            let LoopLocal::Number(number) = locals.values[plan_sum.binding] else {
                unreachable!("the accumulator retains Number storage at the join");
            };
            let sum =
                emit_guarded_integer(number, plan_sum.max_initial, builder, decline, function);
            let schema = builder.runtime_schema();
            let integer_call_slots = self
                .integer_temporaries
                .iter()
                .map(|range| {
                    range.map(|range| IntegerCallSlot {
                        range,
                        value: schema.reserve_i64_local(function),
                    })
                })
                .collect::<Vec<_>>();
            let integer_locals = LoopLocals {
                integer_rows: true,
                integer_call_slots: &integer_call_slots,
                ..locals.clone()
            };
            self.emit_iterations(
                builder,
                plan,
                &integer_locals,
                Some((plan_sum, sum)),
                function,
            );
            sum.load(function);
            function.instruction(&Instruction::F64ConvertI64S);
            number.store(function);
            for slot in integer_call_slots.into_iter().flatten() {
                schema.release_i64_local(slot.value, function);
            }
            schema.release_i64_local(sum, function);
            builder.emit_branch_to_target(finished, function);
            builder.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            finished
        });
        self.emit_iterations(builder, plan, locals, None, function);
        if finished.is_some() {
            builder.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
        if let Some((outer, _)) = &self.outer {
            match builder.local_binding(outer.counter).storage() {
                LocalBindingStorage::Unboxed(counter) => {
                    counter
                        .scalar()
                        .set_constant(f64::from(outer.limit).to_bits() as i64, function);
                }
                LocalBindingStorage::Packed(_) => {
                    let schema = builder.runtime_schema();
                    let bits = schema.reserve_i64_local(function);
                    bits.set_constant(f64::from(outer.limit).to_bits() as i64, function);
                    builder.emit_write_local_binding_number_bits(outer.counter, bits, function);
                    schema.release_i64_local(bits, function);
                }
            }
        }
    }

    fn emit_iterations(
        &self,
        builder: &mut FunctionBuilder<'_>,
        plan: &ScalarNumberLoop,
        locals: &LoopLocals<'_>,
        integer_sum: Option<(&CallAccumulator, I64Local)>,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let outer_loop = self.outer.as_ref().map(|(outer, _)| {
            let remaining = schema.reserve_i32_local(function);
            remaining.set_constant(outer.trips as i32, function);
            let repeat = builder.open_frame(ControlFrameKind::Loop, function);
            (remaining, repeat)
        });
        let array = locals.array();
        array.reset(self.inner.first, function);
        MaskedTrip::counter(self.inner.counter, locals)
            .set_constant(self.inner.first as i32, function);
        let repeat = builder.open_frame(ControlFrameKind::Loop, function);
        array.read_projected_row(locals.integer_rows, builder, function);
        if let Some((accumulator, sum)) = integer_sum {
            sum.load(function);
            let emitted = accumulator.addend.emit_exact_i64(builder, locals, function);
            assert!(emitted, "the admitted call result is a 32-bit integer");
            function.instruction(&Instruction::I64Add);
            sum.store(function);
        } else {
            plan.emit_body(builder, locals, None, function);
        }
        MaskedTrip::advance(self.inner.counter, locals, function);
        array.advance(function);
        MaskedTrip::emit_test(self.inner.counter, self.inner.limit, locals, function);
        builder.emit_branch_if_to_target(repeat, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        if let Some((remaining, repeat)) = outer_loop {
            remaining.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Sub);
            remaining.store(function);
            remaining.load(function);
            builder.emit_branch_if_to_target(repeat, function);
            builder.pop_control(ControlFrameKind::Loop);
            function.instruction(&Instruction::End);
            schema.release_i32_local(remaining, function);
        }
    }
}

struct CallAccumulator {
    binding: usize,
    addend: NumberExpression,
    max_initial: i64,
}

impl CallAccumulator {
    fn new(plan: &ScalarNumberLoop, trips: i64) -> Option<Self> {
        let [NumberStatement::Expression(expression)] = plan.body.as_slice() else {
            return None;
        };
        let (binding, addend) = match expression {
            NumberExpression::Compound(binding, NumberArithmetic::Add, rhs) => (*binding, rhs),
            NumberExpression::Assign(binding, value) => {
                let NumberExpression::Arithmetic(NumberArithmetic::Add, lhs, rhs) = value.as_ref()
                else {
                    return None;
                };
                if !matches!(lhs.as_ref(), NumberExpression::Binding(left) if left == binding) {
                    return None;
                }
                (*binding, rhs)
            }
            _ => return None,
        };
        let NumberExpression::Call(..) = addend.as_ref() else {
            return None;
        };
        if plan.calls.reads_local_binding(binding)
            || plan.bindings[binding].domain != NumberDomain::Number
        {
            return None;
        }
        let max_delta = match addend.intrinsic_domain() {
            NumberDomain::Signed32 => 1_i64 << 31,
            NumberDomain::Unsigned32 => i64::from(u32::MAX),
            _ => return None,
        };
        // The entire ordered source prefix stays integral and exactly
        // representable, even when a later negative delta would cancel it.
        let max_initial = EXACT_ACCUMULATION_LIMIT.checked_sub(trips.checked_mul(max_delta)?)?;
        Some(Self {
            binding,
            addend: addend.as_ref().clone(),
            max_initial: (max_initial >= 0).then_some(max_initial)?,
        })
    }
}

impl ScalarNumberLoop {
    pub(super) fn set_projected(
        &mut self,
        inner: MaskedTrip,
        outer: Option<(MaskedTrip, *const StatementIr)>,
    ) {
        let index = self
            .bindings
            .iter()
            .position(|binding| binding.id == inner.counter)
            .expect("projected loops have a bounded induction binding");
        self.bindings[index].domain = NumberDomain::Signed32;
        let trips =
            i64::from(inner.trips) * outer.as_ref().map_or(1, |(trip, _)| i64::from(trip.trips));
        let integer_sum = CallAccumulator::new(self, trips);
        let integer_temporaries = if integer_sum.is_some() {
            self.calls.integer_temporary_ranges(&self.bindings)
        } else {
            Vec::new()
        };
        self.projected = Some(ProjectedLoop {
            inner,
            outer,
            integer_sum,
            integer_temporaries,
        });
    }
}
