//! Exact zoned calendar arithmetic. Date fields use the retained calendar and
//! local inverse; time fields are elapsed time on the selected epoch.

use super::super::*;
use super::temporal_zone_provider::{
    BrandedTemporalZonedRecordLocals, NormalizedTemporalInstantLocals,
    RegulatedTemporalIsoRecordLocals, ResolvedTemporalZoneLocals, TemporalCalendarSlotLocals,
    TemporalOverflowLocals, TemporalZonedAllocationInput,
};
use crate::gc_types::*;
use crate::intrinsics::temporal::TemporalPrototypeSource;

mod difference;
mod relative;
mod rounding;
pub(super) use relative::{
    TemporalZonedRelativeLargestUnit, TemporalZonedRelativeRoundingSettings,
};
pub(super) use rounding::CompletedTemporalStringRoundingLocals;

#[derive(Clone, Copy)]
pub(super) enum TemporalZonedArithmeticOperation {
    Add,
    Subtract,
}

#[derive(Clone, Copy)]
pub(super) enum TemporalZonedDifferenceOperation {
    Until,
    Since,
}

/// The pair has been produced by an exact epoch operation, rather than by
/// relabelling arbitrary duration or civil-field locals. It has Euclidean
/// nanos, but carries no Instant range proof. Arbitrary duration arithmetic
/// must validate its result; string rounding has a separate grid proof.
pub(super) struct CompletedTemporalEpochArithmeticLocals {
    floor_seconds: I64Local,
    nanosecond: I64Local,
}

impl CompletedTemporalEpochArithmeticLocals {
    pub(super) fn floor_seconds(&self) -> I64Local {
        self.floor_seconds
    }
    pub(super) fn nanosecond(&self) -> I64Local {
        self.nanosecond
    }
    pub(super) fn release(self, builder: &mut FunctionBuilder<'_>, function: &mut Function) {
        builder
            .runtime_schema()
            .release_i64_local(self.nanosecond, function);
        builder
            .runtime_schema()
            .release_i64_local(self.floor_seconds, function);
    }
}

/// Completed balanced ISO arithmetic. Calendar addition checks its prescribed
/// local range before creating this proof; a difference/window probe performs
/// the range checks prescribed by its subsequent inverse operation instead.
/// Other modules cannot manufacture this proof from arbitrary field IDs.
pub(super) struct CompletedTemporalIsoArithmeticLocals {
    fields: [I64Local; 9],
}

impl CompletedTemporalIsoArithmeticLocals {
    pub(super) fn fields(&self) -> &[I64Local; 9] {
        &self.fields
    }
    pub(super) fn release(self, builder: &mut FunctionBuilder<'_>, function: &mut Function) {
        for local in self.fields.into_iter().rev() {
            builder.runtime_schema().release_i64_local(local, function);
        }
    }
}

/// Completed duration conversion and exact zoned difference produce this
/// signed internal duration. Its time pair uses the Duration truncation
/// convention, which is deliberately distinct from a floor-normalized epoch.
pub(super) struct TemporalZonedInternalDurationLocals {
    date: [I64Local; 4],
    seconds: I64Local,
    subsecond: I64Local,
}

impl TemporalZonedInternalDurationLocals {
    pub(super) fn seconds(&self) -> I64Local {
        self.seconds
    }
    pub(super) fn subsecond(&self) -> I64Local {
        self.subsecond
    }
    pub(super) fn release(self, builder: &mut FunctionBuilder<'_>, function: &mut Function) {
        builder
            .runtime_schema()
            .release_i64_local(self.subsecond, function);
        builder
            .runtime_schema()
            .release_i64_local(self.seconds, function);
        for local in self.date.into_iter().rev() {
            builder.runtime_schema().release_i64_local(local, function);
        }
    }
}

impl<'a> FunctionBuilder<'a> {
    pub(super) fn emit_temporal_zoned_internal_duration(
        &mut self,
        is_subtract: I32Local,
        input: &ValueLocals,
        function: &mut Function,
    ) -> Result<TemporalZonedInternalDurationLocals, EmitError> {
        let date = std::array::from_fn(|_| self.runtime_schema().reserve_i64_local(function));
        let seconds = self.runtime_schema().reserve_i64_local(function);
        let subsecond = self.runtime_schema().reserve_i64_local(function);
        let fields = self.reserve_temporal_duration_field_locals(function);
        self.emit_to_temporal_duration(input, &fields, function)?;
        is_subtract.load(function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_temporal_duration_negate_fields(&fields, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_temporal_relative_internal_from_fields(
            &fields, date, seconds, subsecond, function,
        );
        self.release_temporal_duration_field_locals(fields, function);
        Ok(TemporalZonedInternalDurationLocals {
            date,
            seconds,
            subsecond,
        })
    }

    /// AddEpochNanoseconds, keeping whole seconds separate so
    /// the full Temporal range never overflows an i64 nanosecond product.
    fn emit_temporal_zoned_add_elapsed(
        &mut self,
        epoch: &NormalizedTemporalInstantLocals,
        duration: &TemporalZonedInternalDurationLocals,
        function: &mut Function,
    ) -> CompletedTemporalEpochArithmeticLocals {
        let floor_seconds = self.runtime_schema().reserve_i64_local(function);
        let nanosecond = self.runtime_schema().reserve_i64_local(function);
        (epoch.floor_seconds()).load(function);
        (duration.seconds()).load(function);
        function.instruction(&Instruction::I64Add);
        (floor_seconds).store(function);
        (epoch.nanosecond()).load(function);
        (duration.subsecond()).load(function);
        function.instruction(&Instruction::I64Add);
        (nanosecond).store(function);
        // Each remainder has magnitude below 10^9. At most one carry or
        // borrow restores the epoch's [0,10^9) remainder.
        for (compare, adjustment, seconds_adjustment) in [
            (Instruction::I64LtS, 1_000_000_000, -1),
            (Instruction::I64GeS, -1_000_000_000, 1),
        ] {
            (nanosecond).load(function);
            function.instruction(&Instruction::I64Const(if seconds_adjustment < 0 {
                0
            } else {
                1_000_000_000
            }));
            function.instruction(&compare);
            self.open_frame(ControlFrameKind::If, function);
            (nanosecond).load(function);
            function.instruction(&Instruction::I64Const(adjustment));
            function.instruction(&Instruction::I64Add);
            (nanosecond).store(function);
            (floor_seconds).load(function);
            function.instruction(&Instruction::I64Const(seconds_adjustment));
            function.instruction(&Instruction::I64Add);
            (floor_seconds).store(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        CompletedTemporalEpochArithmeticLocals {
            floor_seconds,
            nanosecond,
        }
    }

    fn emit_temporal_zoned_calendar_add(
        &mut self,
        iso: &RegulatedTemporalIsoRecordLocals,
        calendar: &TemporalCalendarSlotLocals,
        duration: &TemporalZonedInternalDurationLocals,
        overflow: &TemporalOverflowLocals,
        function: &mut Function,
    ) -> Result<RegulatedTemporalIsoRecordLocals, EmitError> {
        let destination = self.reserve_temporal_iso_record_result(function);
        let fields: [I64Local; 9] =
            std::array::from_fn(|_| self.runtime_schema().reserve_i64_local(function));
        for (source, destination) in iso.fields().iter().zip(fields) {
            (*source).load(function);
            (destination).store(function);
        }
        self.emit_temporal_add_calendar_date(
            calendar,
            fields[0],
            fields[1],
            fields[2],
            duration.date[0],
            duration.date[1],
            duration.date[2],
            duration.date[3],
            overflow.local(),
            function,
        )?;
        self.emit_temporal_reject_date_time_lower_bound(&fields, function)?;
        // This private completion is constructed only after CalendarDateAdd
        // and the prescribed intermediate ISODateTimeWithinLimits check.
        let completed = CompletedTemporalIsoArithmeticLocals { fields };
        let result =
            self.emit_temporal_iso_record_from_arithmetic_into(destination, &completed, function)?;
        completed.release(self, function);
        Ok(result)
    }

    pub(super) fn emit_temporal_add_zoned_internal_duration(
        &mut self,
        origin: &NormalizedTemporalInstantLocals,
        zone: &ResolvedTemporalZoneLocals,
        calendar: &TemporalCalendarSlotLocals,
        duration: &TemporalZonedInternalDurationLocals,
        overflow: &TemporalOverflowLocals,
        function: &mut Function,
    ) -> Result<NormalizedTemporalInstantLocals, EmitError> {
        let schema = self.runtime_schema();
        let realm = self.emit_execution_realm(function);
        let pending = schema.reserve_completion(function);
        let seconds = schema.reserve_i64_local(function);
        let nano = schema.reserve_i64_local(function);
        let nullable_epoch = schema
            .call_helper(
                crate::runtime_helpers::TemporalAddZonedInternalDurationArguments::new(
                    origin.floor_seconds(),
                    origin.nanosecond(),
                    zone.identifier(),
                    zone.kind_local(),
                    zone.fixed_offset_seconds(),
                    calendar.calendar_id(),
                    duration.date[0],
                    duration.date[1],
                    duration.date[2],
                    duration.date[3],
                    duration.seconds,
                    duration.subsecond,
                    overflow.local(),
                    &realm,
                ),
                self.runtime_helper_base()?,
                function,
            )
            .bind(schema, &pending, seconds, nano, function);
        self.emit_propagate_pending_throw(&pending, &[], function);
        let value = schema.reserve_gc_local(function).initialize(
            nullable_epoch
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        nullable_epoch.clear(function);
        pending.clear(function);
        realm.clear(function);
        Ok(NormalizedTemporalInstantLocals::from_epoch(
            super::temporal::TemporalEpochNanoseconds::from_validated_helper(value, seconds, nano),
        ))
    }

    pub(crate) fn compile_temporal_add_zoned_internal_duration_helper(
        &mut self,
        real: bool,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{
            HelperParameters, TemporalAddZonedInternalDurationParameters,
        };
        if !real {
            return Ok(self
                .temporal_calendar_helper_stub(RuntimeHelperId::TemporalAddZonedInternalDuration));
        }
        let mut function =
            self.begin_helper_body(RuntimeHelperId::TemporalAddZonedInternalDuration);
        let parameters =
            self.helper_parameters::<TemporalAddZonedInternalDurationParameters>(&mut function);
        let schema = self.runtime_schema();
        self.completion().initialize(&mut function);
        let out_epoch = schema
            .reserve_gc_local::<BigIntValue, Nullable>(&mut function)
            .initialize_null(schema, &mut function);
        let out_seconds = schema.reserve_i64_local(&mut function);
        let out_nano = schema.reserve_i64_local(&mut function);
        for slot in [out_seconds, out_nano] {
            function.instruction(&Instruction::I64Const(0));
            slot.store(&mut function);
        }
        let exit = self.open_frame(ControlFrameKind::Block, &mut function);
        self.throw_handler_stack.push(exit);
        let origin = NormalizedTemporalInstantLocals::from_helper_pair(
            self,
            parameters.origin_seconds,
            parameters.origin_nano,
            &mut function,
        );
        let zone = ResolvedTemporalZoneLocals::from_helper_parts(
            schema,
            &parameters.zone_identifier,
            parameters.zone_kind,
            parameters.zone_fixed_seconds,
            &mut function,
        );
        let calendar = TemporalCalendarSlotLocals::from_helper_id(
            self,
            parameters.calendar_id,
            &mut function,
        )?;
        let date: [I64Local; 4] = std::array::from_fn(|_| schema.reserve_i64_local(&mut function));
        for (src, dst) in [
            parameters.dur_years,
            parameters.dur_months,
            parameters.dur_weeks,
            parameters.dur_days,
        ]
        .into_iter()
        .zip(date)
        {
            src.load(&mut function);
            dst.store(&mut function);
        }
        let dur_seconds = schema.reserve_i64_local(&mut function);
        let dur_subsecond = schema.reserve_i64_local(&mut function);
        parameters.dur_seconds.load(&mut function);
        dur_seconds.store(&mut function);
        parameters.dur_subsecond.load(&mut function);
        dur_subsecond.store(&mut function);
        let duration = TemporalZonedInternalDurationLocals {
            date,
            seconds: dur_seconds,
            subsecond: dur_subsecond,
        };
        let ov_local = schema.reserve_i64_local(&mut function);
        parameters.overflow.load(&mut function);
        ov_local.store(&mut function);
        let overflow = self.emit_temporal_overflow_from_raw(ov_local);
        let result = self.emit_temporal_add_zoned_internal_duration_kernel(
            &origin,
            &zone,
            &calendar,
            &duration,
            &overflow,
            &mut function,
        )?;
        out_epoch.replace(
            result
                .epoch_nanoseconds()
                .load(schema, &mut function)
                .nullable(),
            &mut function,
        );
        result.floor_seconds().load(&mut function);
        out_seconds.store(&mut function);
        result.nanosecond().load(&mut function);
        out_nano.store(&mut function);
        result.release(self, &mut function);
        overflow.release(self, &mut function);
        duration.release(self, &mut function);
        calendar.release(self, &mut function);
        zone.release(self, &mut function);
        origin.release(self, &mut function);
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.completion().emit(&mut function);
        out_epoch.load(schema, &mut function);
        out_seconds.load(&mut function);
        out_nano.load(&mut function);
        schema.release_i64_local(out_nano, &mut function);
        schema.release_i64_local(out_seconds, &mut function);
        out_epoch.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    fn emit_temporal_add_zoned_internal_duration_kernel(
        &mut self,
        origin: &NormalizedTemporalInstantLocals,
        zone: &ResolvedTemporalZoneLocals,
        calendar: &TemporalCalendarSlotLocals,
        duration: &TemporalZonedInternalDurationLocals,
        overflow: &TemporalOverflowLocals,
        function: &mut Function,
    ) -> Result<NormalizedTemporalInstantLocals, EmitError> {
        let destination = self.reserve_temporal_instant_result(function);
        let selected_seconds = self.runtime_schema().reserve_i64_local(function);
        let selected_nanosecond = self.runtime_schema().reserve_i64_local(function);
        (duration.date[0]).load(function);
        for local in &duration.date[1..] {
            (*local).load(function);
            function.instruction(&Instruction::I64Or);
        }
        function.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, function);
        // A zero date duration preserves the exact occurrence in a fold.
        // Projecting/reinterpreting it would replace a later occurrence with
        // compatible's earlier occurrence even when adding zero.
        let elapsed = self.emit_temporal_zoned_add_elapsed(origin, duration, function);
        for (source, destination) in [
            (elapsed.floor_seconds(), selected_seconds),
            (elapsed.nanosecond(), selected_nanosecond),
        ] {
            (source).load(function);
            (destination).store(function);
        }
        elapsed.release(self, function);
        function.instruction(&Instruction::Else);
        let snapshot = self.emit_temporal_zone_snapshot(zone, origin, function)?;
        let iso = self.emit_temporal_zone_snapshot_iso_record(&snapshot, function)?;
        let added =
            self.emit_temporal_zoned_calendar_add(&iso, calendar, duration, overflow, function)?;
        let coordinate = self.emit_temporal_local_coordinate_from_iso_record(&added, function)?;
        let disambiguation = self.emit_temporal_constant_disambiguation(
            super::temporal_options::Disambiguation::Compatible,
            function,
        );
        let intermediate = self.emit_temporal_get_epoch_nanoseconds_for(
            zone,
            &coordinate,
            &disambiguation,
            function,
        )?;
        let elapsed = self.emit_temporal_zoned_add_elapsed(&intermediate, duration, function);
        for (source, destination) in [
            (elapsed.floor_seconds(), selected_seconds),
            (elapsed.nanosecond(), selected_nanosecond),
        ] {
            (source).load(function);
            (destination).store(function);
        }
        elapsed.release(self, function);
        intermediate.release(self, function);
        disambiguation.release(self, function);
        coordinate.release(self, function);
        added.release(self, function);
        iso.release(self, function);
        snapshot.release(self, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let completed = CompletedTemporalEpochArithmeticLocals {
            floor_seconds: selected_seconds,
            nanosecond: selected_nanosecond,
        };
        let result = self.emit_temporal_normalized_instant_from_arithmetic_into(
            destination,
            &completed,
            function,
        )?;
        completed.release(self, function);
        Ok(result)
    }

    pub(super) fn emit_temporal_add_duration_to_zoned_date_time(
        &mut self,
        receiver: &BrandedTemporalZonedRecordLocals,
        is_subtract: I32Local,
        duration_input: &ValueLocals,
        options: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let duration =
            self.emit_temporal_zoned_internal_duration(is_subtract, duration_input, function)?;
        // All observable duration and overflow reads finish before the first
        // projection, calendar operation, inverse query or epoch range check.
        let overflow = self.emit_temporal_zoned_overflow(options, function)?;
        let origin = self.emit_temporal_normalized_instant_from_zoned_record(receiver, function)?;
        let zone = self.emit_temporal_zone_from_zoned_record(receiver, function)?;
        let calendar = self.emit_temporal_calendar_from_zoned_record(receiver, function)?;
        let result = self.emit_temporal_add_zoned_internal_duration(
            &origin, &zone, &calendar, &duration, &overflow, function,
        )?;
        self.emit_alloc_temporal_zoned_date_time(
            TemporalZonedAllocationInput::new(&result, &zone, &calendar),
            TemporalPrototypeSource::Intrinsic,
            function,
        )?;
        result.release(self, function);
        calendar.release(self, function);
        zone.release(self, function);
        origin.release(self, function);
        overflow.release(self, function);
        duration.release(self, function);
        Ok(())
    }
}
