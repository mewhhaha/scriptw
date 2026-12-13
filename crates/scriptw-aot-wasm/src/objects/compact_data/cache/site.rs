//! Static read and assignment sites in P.
//!
//! Sites normally keep their records in module globals. Profiled cold reads
//! keep theirs in the ProgramInstance table and delegate lookup to R. R makes
//! each record on the site's first use and fills it. Sites on compact ordinary
//! objects can answer the first record's own slot inline. Loop sites also
//! probe the second record and closed tails inline. R handles the remaining
//! candidates and prototype holders. A write site can replace an existing
//! writable own slot or perform a cached inline shape-transition add above a
//! closed prototype tail inline.
#[cfg(test)]
use super::proof_trace::ProofStep;
use super::*;
use crate::data::PooledLiteralDomain;
use crate::emit::{BuiltinGuardRegion, ControlTarget, ProgramSiteKind};
use crate::gc_types::{EqRefLocal, SiteRecordGlobal};
use crate::runtime_helpers::{
    CachedProgramPropertyRecordArguments, CachedPropertyRecordArguments,
    CachedRuntimePropertyRecordArguments, SharedStaticPropertyReadArguments,
};

/// The key a site's record is made for.
enum SiteKey<'a> {
    /// The site's static key, materialized only when R makes the record.
    Literal(&'a str),
    /// The site's static key, already a String value.
    String(&'a ValueLocals),
}

/// The receiver's representation is independent of the consumer. In
/// particular a truthiness test on a local's property wants a packed
/// result even if the local keeps separate value lanes.
#[derive(Clone, Copy)]
pub(super) enum ReadBase<'a> {
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

#[derive(Clone, Copy)]
pub(super) enum ReadTarget<'a> {
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

impl ReadBase<'_> {
    /// Only the runtime helper needs a packed receiver. Inline hits can
    /// check the reference lane directly, even for an unboxed local.
    fn with_packed(
        self,
        builder: &FunctionBuilder<'_>,
        f: &mut Function,
        emit: impl FnOnce(&EqRefLocal, &mut Function) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        match self {
            Self::Packed(base) => emit(base, f),
            Self::Value(value) => {
                let base = builder.runtime_schema().reserve_eqref_local(f);
                builder.emit_pack_ref_value_to_eqref(value, &base, f);
                emit(&base, f)?;
                base.release(f);
                Ok(())
            }
        }
    }
}

/// A hot site's record or a cold site's static key for the shared [[Set]].
pub(crate) enum StaticWriteSite<'a> {
    Cached(GcLocal<OwnDataReadCache>),
    Literal(&'a str),
    Key(&'a PropertyKeyLocals),
}

impl StaticWriteSite<'_> {
    pub(crate) fn clear(self, f: &mut Function) {
        if let Self::Cached(record) = self {
            record.clear(f);
        }
    }
}

impl FunctionBuilder<'_> {
    /// Tests and updates of source loops can follow the end of their
    /// `continue` target. The enclosing Wasm loop still marks repeated work.
    pub(crate) fn inline_static_property_probe(&self) -> bool {
        (!self.compact_source_operations()
            && !(self.is_source_body && self.functions.share_non_loop_dispatch))
            || (!self.functions.property_access.shares_loops() && self.in_static_property_loop())
    }

    pub(crate) fn in_static_property_loop(&self) -> bool {
        self.control_stack
            .iter()
            .any(|frame| matches!(frame, ControlFrameKind::Loop))
    }

    /// The site's record, from its global; the site's first use asks R to
    /// make it for the site's key and keeps it in the global.
    fn emit_site_record(
        &mut self,
        global: SiteRecordGlobal,
        key: SiteKey<'_>,
        f: &mut Function,
    ) -> Result<GcLocal<OwnDataReadCache>, EmitError> {
        let s = self.runtime_schema();
        self.emit_site_count(global, f);
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            s.reference_type::<OwnDataReadCache>(GcNullability::NonNullable),
        ))));
        let _ = global.load(s, f);
        // Null only until the site's first use.
        f.likely(&Instruction::BrOnNonNull(0));
        let helper_base = self.runtime_helper_base()?;
        let made = match key {
            SiteKey::Literal(name) => {
                let index = self.strings.pooled_string_index(name)?;
                match self.strings.pooled_string_domain(index)? {
                    PooledLiteralDomain::Runtime(index) => s.call_helper(
                        CachedRuntimePropertyRecordArguments::new(GcIndex::Constant(
                            index.ordinal(),
                        )),
                        helper_base,
                        f,
                    ),
                    PooledLiteralDomain::Program(index) => s.call_helper(
                        CachedProgramPropertyRecordArguments::new(
                            self.current_program(),
                            GcIndex::Literal(index),
                        ),
                        helper_base,
                        f,
                    ),
                }
            }
            SiteKey::String(value) => {
                let name = s
                    .reserve_gc_local(f)
                    .initialize(value.cast_reference::<StringValue>(s, f), f);
                let made = s.call_helper(CachedPropertyRecordArguments::new(&name), helper_base, f);
                name.clear(f);
                made
            }
        };
        let made = s
            .reserve_non_null_gc_local(f)
            .initialize(s.helper_reference_on_stack(made), f);
        // `initialize` + `load` fuses to `local.tee`, avoiding a global reload
        // and `ref.as_non_null`.
        global.store(made.load(s, f), f);
        let record = made.load(s, f);
        made.clear(f);
        f.instruction(&Instruction::End);
        Ok(s.reserve_non_null_gc_local(f).initialize(record, f))
    }

    /// Reads `base.<name>` into `value` through the site's record. Only a
    /// site whose base may be an actual OrdinaryObject answers inline, and a
    /// site the execution profile marks hot first proves its dominant kind
    /// of answer inline. The hit entry's Throw propagates from its own
    /// result before it joins the inline hits, so falling through always
    /// has the property's value.
    pub(crate) fn emit_static_read_site(
        &mut self,
        name: &str,
        target: &TypedExpr,
        base: &ValueLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_read_site(
            name,
            target,
            ReadBase::Value(base),
            ReadTarget::Value(value),
            f,
        )
    }

    pub(crate) fn compile_packed_static_read(
        &mut self,
        target: &TypedExpr,
        name: &str,
        destination: &EqRefLocal,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let may_be_ordinary = target.possible_kinds.contains(ValueKind::Object);
        let output = ReadTarget::Packed(destination);
        // Leave nested reads, packed bindings and specialized expressions on
        // their direct packed paths. An ordinary local can instead feed its
        // reference lane to the inline probe without boxing a scalar first.
        if may_be_ordinary
            && self.inline_static_property_probe()
            && matches!(&target.expr, ExprIr::Identifier(name) if name != LEXICAL_THIS_NAME)
            && !self.has_packed_operand(target)
        {
            let base = s.reserve_value_local(f);
            self.compile_expr_to_value(target, &base, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            self.emit_read_site(name, target, ReadBase::Value(&base), output, f)?;
            base.clear(f);
        } else {
            let base = s.reserve_eqref_local(f);
            self.emit_compile_expr_to_packed_eq(target, &base, f)?;
            self.emit_read_site(name, target, ReadBase::Packed(&base), output, f)?;
            base.release(f);
        }
        Ok(())
    }

    fn emit_read_site(
        &mut self,
        name: &str,
        target: &TypedExpr,
        base: ReadBase<'_>,
        value: ReadTarget<'_>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let site = self.next_profiled_site(crate::profile::SiteKind::PropertyRead)?;
        let may_be_ordinary = target.possible_kinds.contains(ValueKind::Object);
        let prediction = if self.compact_source_operations() {
            None
        } else {
            self.functions
                .record_layouts
                .field(self.function_id.as_ref(), target, name)
        };
        let shared_compact = self.compact_source_operations()
            && !self.inline_static_property_probe()
            && !self.functions.collects_profile();
        let cold = self.functions.suppress_static_read_probe(&site)
            || shared_compact
            || (prediction.is_some() && !self.inline_static_property_probe());
        let inline_ordinary = may_be_ordinary && self.inline_static_property_probe() && !cold;
        let specialisation = self.functions.read_specialisation(&site);
        let inline_closed_tail = matches!(
            specialisation,
            Some(crate::profile::ReadSpecialisation::AbsentClosedTail(_))
        );
        // Keep the two-shape probe at repeated loop sites and where the profile
        // selects a closed tail. Only PGO closed-tail sites inline the tail
        // check; non-PGO loop misses delegate closed tails to R.
        let extended_probe = self.in_static_property_loop() || inline_closed_tail;
        let specialisation = specialisation.filter(|kind| {
            !(inline_ordinary
                && matches!(
                    kind,
                    crate::profile::ReadSpecialisation::OwnCompact(_)
                        | crate::profile::ReadSpecialisation::AbsentClosedTail(_)
                ))
        });
        if cold && specialisation.is_none() {
            let slot = self
                .next_program_site(ProgramSiteKind::OwnDataRecord)?
                .index();
            let key = self.strings.pooled_string_index(name)?;
            let (ordinal, runtime_key) = match self.strings.pooled_string_domain(key)? {
                PooledLiteralDomain::Runtime(index) => (GcIndex::Constant(index.ordinal()), 1),
                PooledLiteralDomain::Program(index) => (GcIndex::Literal(index), 0),
            };
            // An inferred hit does not need a site record. Reserve the
            // ordinary shared fallback for mismatches and join while packed.
            let schema = self.runtime_schema();
            let temp = (prediction.is_some() && matches!(value, ReadTarget::Value(_)))
                .then(|| schema.reserve_eqref_local(f));
            let output = temp.as_ref().map(ReadTarget::Packed).unwrap_or(value);
            let hit = if let (Some((layout, field)), ReadTarget::Packed(out)) = (prediction, output)
            {
                let done = self.open_frame(ControlFrameKind::Block, f);
                let miss = self.open_frame(ControlFrameKind::Block, f);
                let object = self.ordinary_read_base(base, miss, f);
                self.emit_record_field(&object, layout, field, out, miss, f)?;
                object.clear(f);
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                Some(done)
            } else {
                None
            };
            base.with_packed(self, f, |base, f| {
                let arguments = SharedStaticPropertyReadArguments::new(
                    base,
                    slot,
                    ordinal,
                    GcIndex::Constant(runtime_key),
                    self.current_environment(),
                    self.current_program(),
                );
                match output {
                    ReadTarget::Packed(out) => {
                        self.emit_call_eq_helper_packed_or_propagate(arguments, out, f)
                    }
                    ReadTarget::Value(out) => self.emit_call_eq_helper_expected_value_or_propagate(
                        crate::gc_types::ExpectedEqKind::Function,
                        arguments,
                        out,
                        f,
                    ),
                }
            })?;
            if hit.is_some() {
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            }
            if let (Some(packed), ReadTarget::Value(out)) = (temp, value) {
                self.emit_unpack_eqref_fast_into_value(&packed, out, f);
                packed.release(f);
            }
            return Ok(());
        }
        let global = self.profiled_site_global(&site)?;
        let record = self.emit_site_record(global, SiteKey::Literal(name), f)?;
        let done = (inline_ordinary || specialisation.is_some())
            .then(|| self.open_frame(ControlFrameKind::Block, f));
        if let (Some(specialisation), Some(done)) = (specialisation, done) {
            self.emit_profiled_read(specialisation, base, &record, value, done, f)?;
        }
        if let (true, Some(done)) = (inline_ordinary, done) {
            proof_step!(ProofStep::InlineCompactRead);
            let miss = self.open_frame(ControlFrameKind::Block, f);
            let object = self.ordinary_read_base(base, miss, f);
            // An unrelated small object can share every key we read. Keep
            // both of its inline cache entries ahead of the array probe.
            let array = prediction.map(|_| self.open_frame(ControlFrameKind::Block, f));
            self.emit_compact_record_hit(
                &object,
                &record,
                value,
                miss,
                array.unwrap_or(miss),
                extended_probe,
                inline_closed_tail,
                f,
            );
            if let Some((layout, field)) = prediction {
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                match value {
                    ReadTarget::Packed(out) => {
                        self.emit_record_field(&object, layout, field, out, miss, f)?
                    }
                    ReadTarget::Value(out) => {
                        let packed = self.runtime_schema().reserve_eqref_local(f);
                        self.emit_record_field(&object, layout, field, &packed, miss, f)?;
                        self.emit_unpack_eqref_fast_into_value(&packed, out, f);
                        packed.release(f);
                    }
                }
            }
            object.clear(f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        base.with_packed(self, f, |packed, f| {
            let arguments = crate::runtime_helpers::CachedPropertyReadArguments::new(
                packed,
                &record,
                self.current_environment(),
                self.current_program(),
            );
            match value {
                ReadTarget::Packed(out) => {
                    self.emit_call_eq_helper_packed_or_propagate(arguments, out, f)
                }
                ReadTarget::Value(out) if inline_ordinary => self
                    .emit_call_eq_helper_expected_value_or_propagate(
                        crate::gc_types::ExpectedEqKind::Function,
                        arguments,
                        out,
                        f,
                    ),
                ReadTarget::Value(out) => {
                    self.emit_call_eq_helper_value_or_propagate(arguments, out, f)
                }
            }
        })?;
        if done.is_some() {
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        record.clear(f);
        Ok(())
    }

    /// Property helpers return the five-lane completion ABI of Main. A
    /// normal result stays on the operand stack until it reaches its output.
    fn open_property_result_block(f: &mut Function) -> crate::LabelDepth {
        f.instruction(&Instruction::Block(BlockType::FunctionType(
            crate::module::StaticSignature::Main.type_index(),
        )));
        f.label_depth()
    }

    fn finish_property_result(
        &self,
        normal: crate::LabelDepth,
        result: crate::runtime_helpers::HelperCompletion,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        result.store_throw_or_branch(normal, self.completion(), self.runtime_schema(), f);
        self.emit_propagate_current_throw(f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Drop); // target
        f.instruction(&Instruction::Drop); // kind
        value.store_value_result(f);
    }

    /// The [[Set]] of PutValue at a static assignment site, its Boolean
    /// into `succeeded`: an existing writable own data property or a cached
    /// shape-transition add above a closed tail that the site's record proves
    /// is stored inline, everything else is the R write entry's with the
    /// record. `key` is the site's String key, `target` the base after
    /// ToObject and `receiver` the original base.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_static_write_site(
        &mut self,
        global: SiteRecordGlobal,
        target: &ValueLocals,
        receiver: &ValueLocals,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        succeeded: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if self.is_cold_emission() {
            self.emit_site_count(global, f);
            return self.emit_static_write_call(
                &StaticWriteSite::Key(key),
                target,
                receiver,
                value,
                succeeded,
                f,
            );
        }
        let hit = self.inline_static_property_probe().then(|| {
            let done = self.open_frame(ControlFrameKind::Block, f);
            let stored = self.open_frame(ControlFrameKind::Block, f);
            (done, stored)
        });
        let record = self.emit_static_write_record_hit(
            global,
            SiteKey::String(key.value()),
            target,
            receiver,
            value,
            hit.map(|(_, stored)| stored),
            f,
        )?;
        let record = StaticWriteSite::Cached(record);
        self.emit_static_write_call(&record, target, receiver, value, succeeded, f)?;
        if let Some((done, _)) = hit {
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            // The [[Set]] of an existing writable own data property or a created
            // data property on an extensible ordinary object is true.
            succeeded.set_scalar(crate::gc_types::ScalarValue::Boolean(true), f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        record.clear(f);
        Ok(())
    }

    /// A plain assignment `base.name = value` at a static write site, after
    /// its base and value. When the site's record proves that the base is an
    /// object whose existing writable own data property PutValue would only
    /// update, or whose absent own key PutValue would add by the cached shape
    /// transition above a closed tail, stores it and branches to `done`:
    /// ToObject of an object and ToPropertyKey of the site's String key
    /// observe nothing. Otherwise falls through with the site's record for
    /// the complete PutValue.
    pub(crate) fn emit_static_assignment_record_packed<'key>(
        &mut self,
        global: SiteRecordGlobal,
        name: &'key str,
        base: &EqRefLocal,
        value: &EqRefLocal,
        done: Option<ControlTarget>,
        f: &mut Function,
    ) -> Result<StaticWriteSite<'key>, EmitError> {
        if self.is_cold_emission() {
            self.emit_site_count(global, f);
            return Ok(StaticWriteSite::Literal(name));
        }
        let record = self.emit_site_record(global, SiteKey::Literal(name), f)?;
        if let Some(done) = done {
            let miss = self.open_frame(ControlFrameKind::Block, f);
            self.emit_own_compact_record_store_packed(base, base, value, &record, miss, f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        Ok(StaticWriteSite::Cached(record))
    }

    pub(crate) fn is_cold_emission(&self) -> bool {
        let miss = self.binding_cell_proof_owner != self.function_id
            || matches!(self.builtin_entry_guard, Some(BuiltinGuardRegion::Miss));
        miss && self.compact_source_operations()
    }

    // Write profiles use just this execution count, including for cold sites
    // where no record is allocated.
    fn emit_site_count(&self, global: SiteRecordGlobal, f: &mut Function) {
        if let Some(counter) = self.functions.profile_site_counter(global) {
            counter.emit_increment(f);
        }
    }

    /// The site's record, after storing and branching to `done` when the
    /// record proves the store.
    #[allow(clippy::too_many_arguments)]
    fn emit_static_write_record_hit(
        &mut self,
        global: SiteRecordGlobal,
        key: SiteKey<'_>,
        target: &ValueLocals,
        receiver: &ValueLocals,
        value: &ValueLocals,
        done: Option<ControlTarget>,
        f: &mut Function,
    ) -> Result<GcLocal<OwnDataReadCache>, EmitError> {
        let record = self.emit_site_record(global, key, f)?;
        let Some(done) = done else {
            return Ok(record);
        };
        let miss = self.open_frame(ControlFrameKind::Block, f);
        self.emit_own_compact_record_store(target, receiver, value, &record, miss, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(record)
    }

    /// PutValue needs the original [[Set]] Boolean for its strict failure
    /// check. ObjectWrite consumes that Boolean, so cold sites use its
    /// OrdinarySet dispatcher directly with the original receiver.
    pub(crate) fn emit_static_write_call(
        &mut self,
        site: &StaticWriteSite<'_>,
        target: &ValueLocals,
        receiver: &ValueLocals,
        value: &ValueLocals,
        succeeded: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        if let StaticWriteSite::Cached(record) = site {
            let packed_target = s.reserve_eqref_local(f);
            self.emit_pack_ref_value_to_eqref(target, &packed_target, f);
            let packed_receiver = if std::ptr::eq(target, receiver) {
                None
            } else {
                let local = s.reserve_eqref_local(f);
                self.emit_pack_ref_value_to_eqref(receiver, &local, f);
                Some(local)
            };
            let packed_value = s.reserve_eqref_local(f);
            self.emit_pack_value_to_eqref(value, &packed_value, f);
            let recv_ref = packed_receiver.as_ref().unwrap_or(&packed_target);
            self.emit_call_i32_bool_helper_or_propagate(
                crate::runtime_helpers::CachedPropertyWriteArguments::new(
                    &packed_target,
                    recv_ref,
                    &packed_value,
                    record,
                    self.current_environment(),
                    self.current_program(),
                ),
                succeeded,
                f,
            )?;
            packed_value.release(f);
            if let Some(local) = packed_receiver {
                local.release(f);
            }
            packed_target.release(f);
            return Ok(());
        }
        let helper_base = self.runtime_helper_base()?;
        let normal = Self::open_property_result_block(f);
        let ordinary_set = |builder: &Self, key: &PropertyKeyLocals, f: &mut Function| {
            s.call_helper(
                crate::runtime_helpers::OrdinarySetArguments::new(
                    target,
                    receiver,
                    key,
                    value,
                    builder.current_environment(),
                    builder.current_program(),
                ),
                helper_base,
                f,
            )
        };
        let result = match site {
            StaticWriteSite::Cached(_) => unreachable!("handled above"),
            StaticWriteSite::Literal(name) => {
                let key = self.emit_function_string_key(name, f)?;
                let result = ordinary_set(self, &key, f);
                key.clear(f);
                result
            }
            StaticWriteSite::Key(key) => ordinary_set(self, key, f),
        };
        self.finish_property_result(normal, result, succeeded, f);
        Ok(())
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_static_write_call`].
    pub(crate) fn emit_static_write_call_packed(
        &mut self,
        site: &StaticWriteSite<'_>,
        target: &EqRefLocal,
        receiver: &EqRefLocal,
        value: &EqRefLocal,
        succeeded: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if let StaticWriteSite::Cached(record) = site {
            self.emit_call_i32_bool_helper_or_propagate(
                crate::runtime_helpers::CachedPropertyWriteArguments::new(
                    target,
                    receiver,
                    value,
                    record,
                    self.current_environment(),
                    self.current_program(),
                ),
                succeeded,
                f,
            )?;
            return Ok(());
        }
        let s = self.runtime_schema();
        let target_val = s.reserve_value_local(f);
        self.emit_unpack_eqref_into_value(target, &target_val, f);
        let receiver_val = if std::ptr::eq(target, receiver) {
            None
        } else {
            let local = s.reserve_value_local(f);
            self.emit_unpack_eqref_into_value(receiver, &local, f);
            Some(local)
        };
        let value_val = s.reserve_value_local(f);
        self.emit_unpack_eqref_into_value(value, &value_val, f);
        let recv_ref = receiver_val.as_ref().unwrap_or(&target_val);
        let result =
            self.emit_static_write_call(site, &target_val, recv_ref, &value_val, succeeded, f);
        value_val.clear(f);
        if let Some(local) = receiver_val {
            local.clear(f);
        }
        target_val.clear(f);
        result
    }

    fn ordinary_read_base(
        &self,
        base: ReadBase<'_>,
        miss: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        let s = self.runtime_schema();
        s.reserve_non_null_gc_local(f).initialize(
            match base {
                ReadBase::Value(v) => v.sealed_reference_or_branch::<OrdinaryObject>(
                    s,
                    self.local_branch_label(miss),
                    f,
                ),
                ReadBase::Packed(v) => v.sealed_reference_or_branch::<OrdinaryObject>(
                    s,
                    self.local_branch_label(miss),
                    f,
                ),
            },
            f,
        )
    }

    /// The prediction may be wrong even within one invocation. Only the
    /// live storage and exact shape authorize the selected field. A null
    /// global (constructor never ran), descriptor change or proxy misses.
    fn emit_record_field(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        layout: &[String],
        slot: u32,
        out: &EqRefLocal,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let names = layout.iter().map(String::as_str).collect::<Vec<_>>();
        let id = self
            .functions
            .next_program_site_index(ProgramSiteKind::CompactShape {
                names: &names,
                attributes: super::super::transition::default_data_attributes(),
            })?;
        let pos = self.functions.cached_compact_shape_site(id)?;
        let expected = s.site_record_global::<CompactDataShape>(pos)?;
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(object, s, f)
                    .reference(),
                f,
            );
        let storage = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        properties.clear(f);
        s.field(ArrayCompactDataStorageSchema::SHAPE)
            .read(&storage, s, f);
        let _ = expected.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(&storage, s, f)
            .reference();
        s.array_type::<PackedValueTable>()
            .read_top(values, GcIndex::Constant(slot), f)
            .store_eq(out, f);
        storage.clear(f);
        Ok(())
    }

    /// Re-prove the first record's inline compact own data slot directly on
    /// `OrdinaryObject.INLINE_SHAPE` and `SLOT0..3`. Loop sites also probe the
    /// second record; only PGO closed-tail sites inline the closed-tail check.
    /// A null inline shape transfers to the array probe if one was planned.
    /// Other misses delegate to R. No receiver check runs JavaScript.
    #[allow(clippy::too_many_arguments)]
    fn emit_compact_record_hit(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        record: &GcLocal<OwnDataReadCache>,
        value: ReadTarget<'_>,
        miss: ControlTarget,
        non_inline: ControlTarget,
        extended_probe: bool,
        inline_closed_tail: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // Proves both inline-compact layout and non-null shape so `ref.eq`
        // against a nullable `record.SHAPE` can never match `null == null`.
        let live_shape = s
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(object, s, f)
            .reference()
            .non_null_or_branch(self.local_branch_label(non_inline), f);
        if extended_probe {
            let live_shape = s.reserve_non_null_gc_local(f).initialize(live_shape, f);
            let slot = s.reserve_i32_local(f);
            self.emit_extended_compact_read(
                object,
                &live_shape,
                record,
                slot,
                value,
                miss,
                inline_closed_tail,
                f,
            );
            s.release_i32_local(slot, f);
            live_shape.clear(f);
        } else {
            let _ = live_shape;
            s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
            let slot = s.reserve_i32_local(f);
            s.field(OwnDataReadCacheSchema::SLOT)
                .read(record, s, f)
                .store(slot, f);
            slot.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32LtS);
            self.emit_branch_if_to_target(miss, f);
            self.emit_inline_compact_site_read_at(object, slot, value, f);
            s.release_i32_local(slot, f);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_extended_compact_read(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        live_shape: &GcLocal<CompactDataShape>,
        record: &GcLocal<OwnDataReadCache>,
        slot: I32Local,
        value: ReadTarget<'_>,
        miss: ControlTarget,
        inline_closed_tail: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let _ = live_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        s.field(OwnDataReadCacheSchema::SLOT).read(record, s, f);
        f.instruction(&Instruction::Else);
        let second = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::NEXT)
                .read(record, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(miss), f),
            f,
        );
        let _ = live_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(&second, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        s.field(OwnDataReadCacheSchema::SLOT).read(&second, s, f);
        second.clear(f);
        f.instruction(&Instruction::End);
        slot.store(f);

        if inline_closed_tail {
            slot.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32GeS);
            self.open_frame(ControlFrameKind::If, f);
            self.emit_inline_compact_site_read_at(object, slot, value, f);
            f.instruction(&Instruction::Else);
            self.emit_inline_closed_tail_or_branch(object, slot, miss, f);
            match value {
                ReadTarget::Value(out) => out.set_undefined(f),
                ReadTarget::Packed(out) => out.set_undefined(s, f),
            }
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        } else {
            slot.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32LtS);
            self.emit_branch_if_to_target(miss, f);
            self.emit_inline_compact_site_read_at(object, slot, value, f);
        }
    }

    /// Keep a slot packed unless the consumer needs separate value lanes.
    fn emit_inline_compact_site_read_at(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        value: ReadTarget<'_>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        match value {
            ReadTarget::Packed(out) => {
                s.emit_ordinary_inline_slot_read_dynamic(object, slot, out, f)
            }
            ReadTarget::Value(out) => {
                let packed = s.reserve_eqref_local(f);
                s.emit_ordinary_inline_slot_read_dynamic(object, slot, &packed, f);
                self.emit_unpack_eqref_fast_into_value(&packed, out, f);
                packed.release(f);
            }
        }
    }

    /// Stores `value` and falls through when the record proves that
    /// OrdinarySet(target, key, value, receiver) only replaces the value of
    /// an existing writable own compact data property (inline on
    /// `OrdinaryObject` or in `ArrayCompactDataStorage.VALUES`) or adds the
    /// key in place by a cached inline shape transition (`count < 4`) above a
    /// closed prototype tail. Every other case branches to `miss` having
    /// written nothing and retaining no temporary root.
    fn emit_own_compact_record_store(
        &mut self,
        target: &ValueLocals,
        receiver: &ValueLocals,
        value: &ValueLocals,
        record: &GcLocal<OwnDataReadCache>,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // A plain assignment passes its base as both.
        if !std::ptr::eq(target, receiver) {
            target.reference().load(f);
            receiver.reference().load(f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
        }
        let object = s.reserve_non_null_gc_local(f).initialize(
            target.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        let stored = self.open_frame(ControlFrameKind::Block, f);
        let out_of_line = self.open_frame(ControlFrameKind::Block, f);
        // Proves inline-compact storage and non-null shape so `ref.eq` against
        // nullable record shapes can never match `null == null`.
        let inline_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(&object, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(out_of_line), f),
            f,
        );
        let add = self.open_frame(ControlFrameKind::Block, f);
        let _ = inline_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(add, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&inline_shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let packed = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        s.emit_ordinary_inline_slot_write_dynamic(&object, slot, &packed, f);
        packed.release(f);
        s.release_i32_local(slot, f);
        self.emit_branch_to_target(stored, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // Cached in-place shape-transition add into inline slots (`count < 4`)
        // above a closed prototype tail: zero storage allocation.
        let _ = inline_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::ADD_PARENT)
            .read(record, s, f);
        f.instruction(&Instruction::RefEq);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&object, s, f);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        s.field(OwnDataReadCacheSchema::ADD_HOLDER)
            .read(record, s, f);
        f.instruction(&Instruction::I32Const(super::write::AddHolder::None.word()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length_top(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&inline_shape, s, f)
                .reference(),
            f,
        );
        count.store(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(
            super::super::INLINE_COMPACT_FIELDS as i32,
        ));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let child = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::ADD_CHILD)
                .read(record, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(miss), f),
            f,
        );
        let tail = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::ADD_TAIL)
            .read(record, s, f)
            .store(tail, f);
        self.emit_inline_closed_tail_or_branch(&object, tail, miss, f);
        s.release_i32_local(tail, f);
        let packed = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        s.emit_ordinary_inline_slot_write_dynamic(&object, count, &packed, f);
        s.field(OrdinaryObjectSchema::INLINE_SHAPE).write(
            &object,
            GcOperand::nullable_reference(&child, s),
            s,
            f,
        );
        packed.release(f);
        child.clear(f);
        s.release_i32_local(count, f);
        inline_shape.clear(f);
        self.emit_branch_to_target(stored, f);

        // Out-of-line compact array storage: existing writable own data slot.
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&object, s, f)
                    .reference(),
                f,
            );
        let array = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        properties.clear(f);
        let array_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let _ = array_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&array_shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        array_shape.clear(f);
        let packed = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(&array, s, f)
            .reference();
        s.array_type::<PackedValueTable>().write_top(
            values,
            slot,
            GcOperand::eq_reference(&packed),
            f,
        );
        packed.release(f);
        s.release_i32_local(slot, f);
        array.clear(f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        object.clear(f);
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_own_compact_record_store`]:
    /// stores `value` directly into inline `SLOT0..3` or `PackedValueTable`
    /// with zero `PackedEqPack`.
    fn emit_own_compact_record_store_packed(
        &mut self,
        target: &EqRefLocal,
        receiver: &EqRefLocal,
        value: &EqRefLocal,
        record: &GcLocal<OwnDataReadCache>,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        if !std::ptr::eq(target, receiver) {
            target.load(f);
            receiver.load(f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
        }
        let object = s.reserve_non_null_gc_local(f).initialize(
            target.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        let stored = self.open_frame(ControlFrameKind::Block, f);
        let out_of_line = self.open_frame(ControlFrameKind::Block, f);
        let inline_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(&object, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(out_of_line), f),
            f,
        );
        let add = self.open_frame(ControlFrameKind::Block, f);
        let _ = inline_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(add, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&inline_shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        s.emit_ordinary_inline_slot_write_dynamic(&object, slot, value, f);
        s.release_i32_local(slot, f);
        self.emit_branch_to_target(stored, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // Cached in-place shape-transition add into inline slots (`count < 4`)
        // above a closed prototype tail: zero storage allocation.
        let _ = inline_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::ADD_PARENT)
            .read(record, s, f);
        f.instruction(&Instruction::RefEq);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&object, s, f);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        s.field(OwnDataReadCacheSchema::ADD_HOLDER)
            .read(record, s, f);
        f.instruction(&Instruction::I32Const(super::write::AddHolder::None.word()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length_top(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&inline_shape, s, f)
                .reference(),
            f,
        );
        count.store(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(
            super::super::INLINE_COMPACT_FIELDS as i32,
        ));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let child = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::ADD_CHILD)
                .read(record, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(miss), f),
            f,
        );
        let tail = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::ADD_TAIL)
            .read(record, s, f)
            .store(tail, f);
        self.emit_inline_closed_tail_or_branch(&object, tail, miss, f);
        s.release_i32_local(tail, f);
        s.emit_ordinary_inline_slot_write_dynamic(&object, count, value, f);
        s.field(OrdinaryObjectSchema::INLINE_SHAPE).write(
            &object,
            GcOperand::nullable_reference(&child, s),
            s,
            f,
        );
        child.clear(f);
        s.release_i32_local(count, f);
        inline_shape.clear(f);
        self.emit_branch_to_target(stored, f);

        // Out-of-line compact array storage: existing writable own data slot.
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&object, s, f)
                    .reference(),
                f,
            );
        let array = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        properties.clear(f);
        let array_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let _ = array_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&array_shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        array_shape.clear(f);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(&array, s, f)
            .reference();
        s.array_type::<PackedValueTable>().write_top(
            values,
            slot,
            GcOperand::eq_reference(value),
            f,
        );
        s.release_i32_local(slot, f);
        array.clear(f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        object.clear(f);
    }
}
