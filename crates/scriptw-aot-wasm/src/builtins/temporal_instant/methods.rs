use super::super::temporal_options::TemporalUnit;
use super::super::temporal_plain_date_time_methods::TemporalDateTimeDifferenceSettingsPlan;
use super::*;

#[derive(Clone, Copy)]
pub(in crate::builtins) enum InstantArithmetic {
    Add,
    Subtract,
}
#[derive(Clone, Copy)]
pub(in crate::builtins) enum InstantDifference {
    Until,
    Since,
}

impl FunctionBuilder<'_> {
    pub(in crate::builtins) fn emit_temporal_instant_add_or_subtract(
        &mut self,
        operation: InstantArithmetic,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let context = self.current_function_context().ok_or_else(|| {
            EmitError::unsupported(
                "Temporal.Instant add/subtract requires an actual callable context",
            )
        })?;
        let schema = self.runtime_schema();
        let this_value = schema.reserve_value_local(f);
        this_value.copy_from(
            self.body_entry_locals()
                .ok_or_else(|| EmitError::unsupported("Instant add/subtract entry absent"))?
                .this_value(),
            f,
        );
        let input = schema.reserve_value_local(f);
        self.emit_builtin_arg_to_value(0, &input, f);
        let mode = match operation {
            InstantArithmetic::Add => 0i32,
            InstantArithmetic::Subtract => 1i32,
        };
        schema
            .call_helper(
                crate::runtime_helpers::TemporalInstantAddSubtractArguments::new(
                    &this_value,
                    &input,
                    GcIndex::Constant(mode as u32),
                    context,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(self.completion(), f);
        input.clear(f);
        this_value.clear(f);
        self.emit_propagate_current_throw_if_needed(f);
        Ok(())
    }

    pub(crate) fn compile_temporal_instant_add_subtract_helper(
        &mut self,
        real: bool,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{HelperParameters, TemporalInstantAddSubtractParameters};
        if !real {
            return Ok(self.temporal_calendar_helper_stub(
                RuntimeHelperId::TemporalInstantAddSubtract,
            ));
        }
        let mut f = self.begin_helper_body(RuntimeHelperId::TemporalInstantAddSubtract);
        let parameters = self.helper_parameters::<TemporalInstantAddSubtractParameters>(&mut f);
        let schema = self.runtime_schema();
        let record = self.emit_temporal_record_from_value::<TemporalInstantObject>(
            &parameters.this_value,
            &mut f,
        )?;
        let epoch = self.emit_temporal_instant_epoch_from_record(&record, &mut f)?;
        let seconds = schema.reserve_i64_local(&mut f);
        let subseconds = schema.reserve_i64_local(&mut f);
        let duration_seconds = schema.reserve_i64_local(&mut f);
        let duration_subseconds = schema.reserve_i64_local(&mut f);
        let duration = self.reserve_temporal_duration_field_locals(&mut f);
        self.emit_to_temporal_duration(&parameters.first, &duration, &mut f)?;
        // The complete Duration sweep/validation precedes rejecting date units.
        for unit in [
            TemporalUnit::Year,
            TemporalUnit::Month,
            TemporalUnit::Week,
            TemporalUnit::Day,
        ] {
            duration.number_bits(unit).load(&mut f);
            f.instruction(&Instruction::I64Eqz);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, &mut f);
            self.emit_temporal_error_and_return(
                scriptw_ir::NativeErrorKind::RangeError,
                RuntimeErrorMessage::TEMPORAL_INSTANT_ARITHMETIC_DOES_NOT_ACCEPT_DATE_UNITS,
                &mut f,
            )?;
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        epoch.floor_seconds().load(&mut f);
        seconds.store(&mut f);
        epoch.nanosecond().load(&mut f);
        subseconds.store(&mut f);
        self.emit_temporal_duration_normalize_seconds(
            &duration,
            TemporalUnit::Hour,
            duration_seconds,
            duration_subseconds,
            &mut f,
        );
        parameters.mode.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        for (target, source) in [
            (seconds, duration_seconds),
            (subseconds, duration_subseconds),
        ] {
            target.load(&mut f);
            source.load(&mut f);
            f.instruction(&Instruction::I64Sub);
            target.store(&mut f);
        }
        f.instruction(&Instruction::Else);
        for (target, source) in [
            (seconds, duration_seconds),
            (subseconds, duration_subseconds),
        ] {
            target.load(&mut f);
            source.load(&mut f);
            f.instruction(&Instruction::I64Add);
            target.store(&mut f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_temporal_duration_renormalize(seconds, subseconds, &mut f);
        self.emit_temporal_normalize_seconds_and_subseconds(seconds, subseconds, &mut f);
        let value = self.emit_temporal_epoch_nanoseconds_bigint(seconds, subseconds, &mut f);
        let result = self.emit_temporal_instant_validated_epoch(&value, &mut f)?;
        self.emit_alloc_temporal_instant(&result, TemporalPrototypeSource::Intrinsic, &mut f)?;
        result.clear(self, &mut f);
        value.clear(&mut f);
        self.release_temporal_duration_field_locals(duration, &mut f);
        for local in [duration_subseconds, duration_seconds, subseconds, seconds] {
            schema.release_i64_local(local, &mut f);
        }
        epoch.clear(self, &mut f);
        record.clear(&mut f);
        self.completion().emit(&mut f);
        self.clear_helper_function_context(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(in crate::builtins) fn emit_temporal_instant_until_or_since(
        &mut self,
        operation: InstantDifference,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let context = self.current_function_context().ok_or_else(|| {
            EmitError::unsupported(
                "Temporal.Instant until/since requires an actual callable context",
            )
        })?;
        let schema = self.runtime_schema();
        let this_value = schema.reserve_value_local(f);
        this_value.copy_from(
            self.body_entry_locals()
                .ok_or_else(|| EmitError::unsupported("Instant until/since entry absent"))?
                .this_value(),
            f,
        );
        let input = schema.reserve_value_local(f);
        let options = schema.reserve_value_local(f);
        self.emit_builtin_arg_to_value(0, &input, f);
        self.emit_builtin_arg_to_value(1, &options, f);
        let mode = match operation {
            InstantDifference::Until => 0i32,
            InstantDifference::Since => 1i32,
        };
        schema
            .call_helper(
                crate::runtime_helpers::TemporalInstantSinceUntilArguments::new(
                    &this_value,
                    &input,
                    &options,
                    GcIndex::Constant(mode as u32),
                    context,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(self.completion(), f);
        options.clear(f);
        input.clear(f);
        this_value.clear(f);
        self.emit_propagate_current_throw_if_needed(f);
        Ok(())
    }

    pub(crate) fn compile_temporal_instant_since_until_helper(
        &mut self,
        real: bool,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{HelperParameters, TemporalInstantSinceUntilParameters};
        if !real {
            return Ok(self.temporal_calendar_helper_stub(
                RuntimeHelperId::TemporalInstantSinceUntil,
            ));
        }
        let mut f = self.begin_helper_body(RuntimeHelperId::TemporalInstantSinceUntil);
        let parameters = self.helper_parameters::<TemporalInstantSinceUntilParameters>(&mut f);
        let schema = self.runtime_schema();
        let record = self.emit_temporal_record_from_value::<TemporalInstantObject>(
            &parameters.this_value,
            &mut f,
        )?;
        let receiver = self.emit_temporal_instant_epoch_from_record(&record, &mut f)?;
        let seconds = schema.reserve_i64_local(&mut f);
        let subseconds = schema.reserve_i64_local(&mut f);
        let duration = self.reserve_temporal_duration_field_locals(&mut f);
        let other = self.emit_temporal_to_instant_epoch(&parameters.first, &mut f)?;
        let settings = self.emit_temporal_date_time_difference_settings(
            &parameters.second,
            TemporalDateTimeDifferenceSettingsPlan::Instant,
            parameters.mode,
            &mut f,
        )?;
        other.floor_seconds().load(&mut f);
        receiver.floor_seconds().load(&mut f);
        f.instruction(&Instruction::I64Sub);
        seconds.store(&mut f);
        other.nanosecond().load(&mut f);
        receiver.nanosecond().load(&mut f);
        f.instruction(&Instruction::I64Sub);
        subseconds.store(&mut f);
        self.emit_temporal_duration_renormalize(seconds, subseconds, &mut f);
        self.emit_temporal_round_difference_time(
            seconds,
            subseconds,
            settings.smallest_unit(),
            settings.rounding_increment(),
            settings.rounding_mode(),
            &mut f,
        );
        parameters.mode.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        for local in [seconds, subseconds] {
            f.instruction(&Instruction::I64Const(0));
            local.load(&mut f);
            f.instruction(&Instruction::I64Sub);
            local.store(&mut f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_temporal_duration_balance(
            seconds,
            subseconds,
            settings.largest_unit(),
            &duration,
            &mut f,
        )?;
        self.emit_create_temporal_duration(&duration, &mut f)?;
        settings.release(self, &mut f);
        other.clear(self, &mut f);
        self.release_temporal_duration_field_locals(duration, &mut f);
        schema.release_i64_local(subseconds, &mut f);
        schema.release_i64_local(seconds, &mut f);
        receiver.clear(self, &mut f);
        record.clear(&mut f);
        self.completion().emit(&mut f);
        self.clear_helper_function_context(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
