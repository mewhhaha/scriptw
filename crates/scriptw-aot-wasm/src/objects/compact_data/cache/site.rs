//! Static read and assignment sites in P.
//!
//! Sites normally keep their records in module globals. Profiled cold reads
//! keep theirs in the ProgramInstance table and delegate lookup to R. R makes
//! each record on the site's first use and fills it. Sites on compact ordinary
//! objects can answer the first record's own slot inline. Loop sites also
//! probe the second record and closed tails inline. R handles the remaining
//! candidates and prototype holders. A write site can replace an existing
//! writable own slot inline.
#[cfg(test)]
use super::proof_trace::ProofStep;
use super::*;
use crate::data::PooledLiteralDomain;
use crate::emit::{BuiltinGuardRegion, ControlTarget, ProgramSiteKind};
use crate::gc_types::SiteRecordGlobal;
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
        !self.compact_source_operations()
            || (!self.functions.property_access.shares_loops() && self.in_static_property_loop())
    }

    fn in_static_property_loop(&self) -> bool {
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
        let made = s.helper_reference_on_stack(made);
        global.store(made, f);
        let record = global.load(s, f).require_non_null(f);
        f.instruction(&Instruction::End);
        Ok(s.reserve_gc_local(f).initialize(record, f))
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
        may_be_ordinary: bool,
        base: &ValueLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let site = self.next_profiled_site(crate::profile::SiteKind::PropertyRead)?;
        let cold = self.functions.suppress_static_read_probe(&site);
        let inline_ordinary = may_be_ordinary && self.inline_static_property_probe() && !cold;
        let specialisation = self.functions.read_specialisation(&site);
        // Keep the wider probe at repeated loop sites and where the profile
        // selects a closed tail. Other sites pay only for the first own slot.
        let extended_probe = self.in_static_property_loop()
            || matches!(
                specialisation,
                Some(crate::profile::ReadSpecialisation::AbsentClosedTail(_))
            );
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
            let normal = Self::open_property_result_block(f);
            let result = s.call_helper(
                SharedStaticPropertyReadArguments::new(
                    base,
                    slot,
                    ordinal,
                    GcIndex::Constant(runtime_key),
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            );
            self.finish_property_result(normal, result, value, f);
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
            self.emit_compact_record_hit(base, &record, value, miss, extended_probe, f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        let normal = Self::open_property_result_block(f);
        let result = s.call_helper(
            crate::runtime_helpers::CachedPropertyReadArguments::new(
                base,
                &record,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            f,
        );
        self.finish_property_result(normal, result, value, f);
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
    pub(crate) fn emit_static_assignment_record<'key>(
        &mut self,
        global: SiteRecordGlobal,
        name: &'key str,
        base: &ValueLocals,
        value: &ValueLocals,
        done: Option<ControlTarget>,
        f: &mut Function,
    ) -> Result<StaticWriteSite<'key>, EmitError> {
        if self.is_cold_emission() {
            self.emit_site_count(global, f);
            return Ok(StaticWriteSite::Literal(name));
        }
        self.emit_static_write_record_hit(
            global,
            SiteKey::Literal(name),
            base,
            base,
            value,
            done,
            f,
        )
        .map(StaticWriteSite::Cached)
    }

    fn is_cold_emission(&self) -> bool {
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
            StaticWriteSite::Cached(record) => s.call_helper(
                crate::runtime_helpers::CachedPropertyWriteArguments::new(
                    target,
                    receiver,
                    value,
                    record,
                    self.current_environment(),
                    self.current_program(),
                ),
                helper_base,
                f,
            ),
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

    /// Re-prove the first record's compact own data slot. Loop sites and
    /// profiled closed tails also probe two candidates and the live tail.
    /// The receiver checks never run JavaScript, and `value` may alias `base`.
    fn emit_compact_record_hit(
        &mut self,
        base: &ValueLocals,
        record: &GcLocal<OwnDataReadCache>,
        value: &ValueLocals,
        miss: ControlTarget,
        extended_probe: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let receiver =
            base.sealed_reference_or_branch::<OrdinaryObject>(s, self.local_branch_label(miss), f);
        let (properties, object) = if extended_probe {
            let object = s.reserve_non_null_gc_local(f).initialize(receiver, f);
            let properties = s
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, s, f)
                .reference();
            (properties, Some(object))
        } else {
            let properties = s
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read_top(receiver, f)
                .reference();
            (properties, None)
        };
        let properties = s.reserve_non_null_gc_local(f).initialize(properties, f);
        let storage = s.reserve_non_null_gc_local(f).initialize(
            s.emit_compact_storage_or_branch(&properties, self.local_branch_label(miss), f),
            f,
        );
        properties.clear(f);

        let slot = s.reserve_i32_local(f);
        if let Some(object) = object {
            self.emit_extended_compact_read(&object, &storage, record, slot, value, miss, f);
            object.clear(f);
        } else {
            s.field(CompactDataStorageSchema::SHAPE)
                .read(&storage, s, f);
            s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
            s.field(OwnDataReadCacheSchema::SLOT)
                .read(record, s, f)
                .store(slot, f);
            slot.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32LtS);
            self.emit_branch_if_to_target(miss, f);
            s.emit_compact_recorded_value_at(&storage, slot, value, f);
        }
        s.release_i32_local(slot, f);
        storage.clear(f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_extended_compact_read(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        storage: &GcLocal<CompactDataStorage>,
        record: &GcLocal<OwnDataReadCache>,
        slot: I32Local,
        value: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let live_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(CompactDataStorageSchema::SHAPE)
                .read(storage, s, f)
                .reference(),
            f,
        );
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
        live_shape.clear(f);

        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.emit_compact_recorded_value_at(storage, slot, value, f);
        f.instruction(&Instruction::Else);
        self.emit_inline_closed_tail_or_branch(object, slot, miss, f);
        value.set_undefined(f);
        f.instruction(&Instruction::End);
    }

    /// Stores `value` and falls through when the record proves that
    /// OrdinarySet(target, key, value, receiver) only replaces the value of
    /// an existing writable own compact data property (with all needed SoA
    /// backings present for array storage). Every other case branches to
    /// `miss` having written nothing and retaining no temporary root.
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
        let object = target.sealed_reference_or_branch::<OrdinaryObject>(
            s,
            self.local_branch_label(miss),
            f,
        );
        let properties = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read_top(object, f)
                .reference(),
            f,
        );
        let storage = s.reserve_non_null_gc_local(f).initialize(
            s.emit_compact_storage_or_branch(&properties, self.local_branch_label(miss), f),
            f,
        );
        properties.clear(f);
        let live_shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(CompactDataStorageSchema::SHAPE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        let _ = live_shape.load(s, f);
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
            .read(&live_shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        live_shape.clear(f);
        let stored = self.open_frame(ControlFrameKind::Block, f);
        let array_store = self.open_frame(ControlFrameKind::Block, f);
        let inline = s.reserve_non_null_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<InlineCompactDataStorage>(
                s,
                self.local_branch_label(array_store),
                f,
            ),
            f,
        );
        self.emit_inline_compact_recorded_store_at(&inline, slot, value, f);
        inline.clear(f);
        self.emit_branch_to_target(stored, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let array = s.reserve_non_null_gc_local(f).initialize(
            storage
                .load(s, f)
                .cast_subtype::<ArrayCompactDataStorage>(s, f),
            f,
        );
        self.emit_array_compact_backed_store_or_branch(&array, slot, value, miss, f);
        array.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        storage.clear(f);
    }
}
