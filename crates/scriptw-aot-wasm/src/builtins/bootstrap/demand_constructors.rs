//! Canonical constructors built on their first canonical read. Each is
//! covered by a complete constructor layout and named by its eagerly built
//! prototype's layout row, so later construction changes no property order.
//! The canonical slot holds the Undefined placeholder until then.

use super::*;
use crate::heap::{
    DemandBoxedPrototype, DemandCallable, DemandConstructor, DemandDynamicFunction,
    DemandGlobalRecipe, DemandHostFunction, DemandNamespace, DemandPrototype,
};
use crate::intrinsics::property_layouts::IntrinsicPropertyRecipe;
use crate::runtime_helpers::{HelperParameters, RealmEnsureConstructorParameters};

impl FunctionBuilder<'_> {
    /// Deferring a constructor that adds its own `prototype.constructor` data
    /// property would append that property after the prototype's others.
    fn validate_demand_constructor(&self, demand: DemandConstructor) -> Result<(), EmitError> {
        let builtin = demand.builtin();
        let meta = self.functions.get(&builtin.function_id()).ok_or_else(|| {
            EmitError::unsupported("demand constructor lacks its planned native entry")
        })?;
        if meta.standard_builtin != Some(builtin)
            || !builtin.constructable()
            || standard_builtin_constructor_realm_slot(builtin)
                .map(NonArrayRealmIntrinsicSlot::gc_index)
                != Some(demand.slot().gc_index())
            || IntrinsicPropertyLayoutId::for_constructor(meta)?.is_none()
        {
            return Err(EmitError::unsupported(
                "demand constructor requires a complete constructor layout",
            ));
        }
        if matches!(
            demand,
            DemandConstructor::Proxy | DemandConstructor::Iterator
        ) {
            // Proxy has no prototype property; Iterator.prototype.constructor
            // is an accessor whose native getter performs a canonical read.
            return Ok(());
        }
        let layout = match demand.prototype_slot() {
            Some(slot) => IntrinsicPropertyLayoutId::for_prototype(slot).ok_or_else(|| {
                EmitError::unsupported("demand constructor prototype requires a complete layout")
            })?,
            None => IntrinsicPropertyLayoutId::ArrayPrototype,
        }
        .layout()?;
        let named = layout.properties().iter().any(|property| {
            matches!(property.key, IntrinsicKey::Name("constructor"))
                && matches!(property.recipe, IntrinsicPropertyRecipe::ReadyRealmSlot(slot)
                    if slot.gc_index() == demand.slot().gc_index())
        });
        if !named {
            return Err(EmitError::unsupported(
                "demand constructor prototype must name it through a layout row",
            ));
        }
        Ok(())
    }

    /// Builds one canonical constructor in its defining Realm. Every caller
    /// has observed the placeholder; a slot outside the closed set traps.
    pub(crate) fn compile_realm_ensure_constructor_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::RealmEnsureConstructor);
        let parameters = self.helper_parameters::<RealmEnsureConstructorParameters>(&mut function);
        let schema = self.runtime_schema();
        let context = self.emit_realm_function_materialization_context_from_realm(
            &parameters.realm,
            &mut function,
        );
        if self.is_pruned_runtime() {
            // Share one allocation, public-prototype cache and Realm-slot store
            // epilogue across all live demand constructors.
            struct SharedDemandConstructor {
                slot_index: i32,
                proto_slot: i32,
                source_ordinal: i32,
                span: crate::data::RPropertyLayoutSpan,
                meta: WasmFunctionMeta,
            }
            let mut entries = Vec::new();
            for demand in DemandConstructor::ALL {
                let Some(meta) = self.functions.get(&demand.builtin().function_id()).cloned()
                else {
                    continue;
                };
                self.validate_demand_constructor(demand)?;
                let layout = IntrinsicPropertyLayoutId::for_constructor(&meta)?
                    .expect("validated demand constructor has layout");
                let span = self.strings.intrinsic_property_layout_span(layout)?;
                let index = self.strings.pooled_string_index(&meta.to_string_value)?;
                let crate::data::PooledLiteralDomain::Runtime(source) =
                    self.strings.pooled_string_domain(index)?
                else {
                    return Err(EmitError::unsupported(
                        "demand constructor source must belong to runtime string table",
                    ));
                };
                let proto_slot = match demand {
                    DemandConstructor::Proxy => -2,
                    DemandConstructor::Array => -1,
                    other => other
                        .prototype_slot()
                        .expect("non-Array demand constructor carries prototype slot")
                        .gc_index() as i32,
                };
                entries.push(SharedDemandConstructor {
                    slot_index: demand.slot().gc_index() as i32,
                    proto_slot,
                    source_ordinal: source.ordinal() as i32,
                    span,
                    meta,
                });
            }
            if !entries.is_empty() {
                let matched = schema.reserve_i32_local(&mut function);
                let proto_slot = schema.reserve_i32_local(&mut function);
                let source_ordinal = schema.reserve_i32_local(&mut function);
                let addr = schema.reserve_i32_local(&mut function);
                let count = schema.reserve_i32_local(&mut function);
                let group_count = schema.reserve_i32_local(&mut function);
                let index_addr = schema.reserve_i32_local(&mut function);
                let index_mask = schema.reserve_i32_local(&mut function);
                let code_slot = schema
                    .reserve_gc_local::<ExecutableCode, Nullable>(&mut function)
                    .initialize_null(schema, &mut function);
                matched.set_constant(0, &mut function);
                proto_slot.set_constant(-2, &mut function);
                source_ordinal.set_constant(0, &mut function);
                addr.set_constant(0, &mut function);
                count.set_constant(0, &mut function);
                group_count.set_constant(0, &mut function);
                index_addr.set_constant(0, &mut function);
                index_mask.set_constant(0, &mut function);
                for entry in &entries {
                    parameters.slot.load(&mut function);
                    function.instruction(&Instruction::I32Const(entry.slot_index));
                    function.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, &mut function);
                    matched.set_constant(1, &mut function);
                    proto_slot.set_constant(entry.proto_slot, &mut function);
                    source_ordinal.set_constant(entry.source_ordinal, &mut function);
                    addr.set_constant(entry.span.address() as i32, &mut function);
                    count.set_constant(entry.span.count() as i32, &mut function);
                    group_count.set_constant(entry.span.group_count() as i32, &mut function);
                    index_addr.set_constant(entry.span.index_address() as i32, &mut function);
                    index_mask.set_constant(
                        entry.span.index_capacity().saturating_sub(1) as i32,
                        &mut function,
                    );
                    let code = entry.meta.entry.emit_executable_code(
                        entry.meta.class_element_execution_kind,
                        schema,
                        &mut function,
                    )?;
                    code_slot.replace(code.nullable(), &mut function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                }
                matched.load(&mut function);
                self.open_frame(ControlFrameKind::If, &mut function);
                let prototype = schema.reserve_value_local(&mut function);
                prototype.set_undefined(&mut function);
                proto_slot.load(&mut function);
                function.instruction(&Instruction::I32Const(-1));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                let array = schema.reserve_gc_local(&mut function).initialize(
                    self.emit_load_realm_array_prototype(&parameters.realm, &mut function),
                    &mut function,
                );
                prototype.set_reference(&array, schema, &mut function);
                array.clear(&mut function);
                function.instruction(&Instruction::Else);
                proto_slot.load(&mut function);
                function.instruction(&Instruction::I32Const(0));
                function.instruction(&Instruction::I32GeS);
                self.open_frame(ControlFrameKind::If, &mut function);
                let intrinsics = schema.reserve_gc_local(&mut function).initialize(
                    schema
                        .struct_type::<RealmRecord>()
                        .field(RealmRecordSchema::INTRINSICS)
                        .read(&parameters.realm, schema, &mut function)
                        .reference(),
                    &mut function,
                );
                let stored = schema.reserve_gc_local(&mut function).initialize(
                    schema
                        .array_type::<IntrinsicTable>()
                        .read(&intrinsics, proto_slot, schema, &mut function)
                        .reference(),
                    &mut function,
                );
                intrinsics.clear(&mut function);
                self.emit_ensure_demand_constructor(
                    &parameters.realm,
                    &stored,
                    Some(proto_slot),
                    0,
                    &mut function,
                );
                self.emit_read_completed_intrinsic(&stored, &prototype, &mut function);
                stored.clear(&mut function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);

                let fn_proto = schema.reserve_value_local(&mut function);
                fn_proto.set_reference(context.function_prototype(), schema, &mut function);
                let properties = schema.reserve_gc_local(&mut function).initialize(
                    schema.struct_type::<IntrinsicPropertyStorage>().construct(
                        (
                            GcOperand::reference(&parameters.realm, schema),
                            GcOperand::i32_local(addr),
                            GcOperand::i32_local(count),
                            GcOperand::i32_local(group_count),
                            GcOperand::i32_local(index_addr),
                            GcOperand::i32_local(index_mask),
                            GcOperand::null(schema),
                        ),
                        &mut function,
                    ),
                    &mut function,
                );
                let storage = schema.reserve_gc_local(&mut function).initialize(
                    properties.load(schema, &mut function).upcast(),
                    &mut function,
                );
                let mutable = schema.reserve_i32_local(&mut function);
                mutable.set_constant(0, &mut function);
                let header = schema.reserve_gc_local(&mut function).initialize(
                    self.emit_alloc_object_header_with_storage(
                        &fn_proto,
                        mutable,
                        &storage,
                        &mut function,
                    ),
                    &mut function,
                );
                schema.release_i32_local(mutable, &mut function);
                storage.clear(&mut function);
                properties.clear(&mut function);
                fn_proto.clear(&mut function);

                let code = schema.reserve_gc_local(&mut function).initialize(
                    code_slot
                        .load(schema, &mut function)
                        .require_non_null(&mut function),
                    &mut function,
                );
                let constructor = schema.reserve_gc_local(&mut function).initialize(
                    schema.helper_reference_on_stack(schema.call_helper(
                        crate::runtime_helpers::IntrinsicConstructorAllocateArguments::new(
                            &header,
                            &code,
                            &parameters.realm,
                            source_ordinal,
                        ),
                        self.runtime_helper_base()?,
                        &mut function,
                    )),
                    &mut function,
                );
                proto_slot.load(&mut function);
                function.instruction(&Instruction::I32Const(-2));
                function.instruction(&Instruction::I32Ne);
                self.open_frame(ControlFrameKind::If, &mut function);
                let cached_proto = schema
                    .reserve_gc_local::<StoredValue, NonNullable>(&mut function)
                    .initialize(
                        schema
                            .struct_type::<StoredValue>()
                            .from_value(&prototype, &mut function),
                        &mut function,
                    );
                schema
                    .struct_type::<FunctionObject>()
                    .field(FunctionObjectSchema::PUBLIC_PROTOTYPE_CACHE)
                    .write(
                        &constructor,
                        GcOperand::reference(&cached_proto, schema),
                        schema,
                        &mut function,
                    );
                cached_proto.clear(&mut function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                let ctor_value = schema.reserve_value_local(&mut function);
                ctor_value.set_reference(&constructor, schema, &mut function);
                self.emit_store_realm_intrinsic_at_gc_index(
                    &parameters.realm,
                    parameters.slot,
                    &ctor_value,
                    &mut function,
                );
                ctor_value.clear(&mut function);
                constructor.clear(&mut function);
                code.clear(&mut function);
                header.clear(&mut function);
                prototype.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                code_slot.clear(&mut function);
                for local in [
                    index_mask,
                    index_addr,
                    group_count,
                    count,
                    addr,
                    source_ordinal,
                    proto_slot,
                    matched,
                ] {
                    schema.release_i32_local(local, &mut function);
                }
            }
        } else {
            for demand in DemandConstructor::ALL {
                if self
                    .functions
                    .get(&demand.builtin().function_id())
                    .is_none()
                {
                    continue;
                }
                self.validate_demand_constructor(demand)?;
                parameters.slot.load(&mut function);
                function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                match demand.prototype_slot() {
                    Some(slot) => self.emit_bootstrap_constructor_from_slot(
                        demand.builtin(),
                        &context,
                        slot,
                        &mut function,
                    )?,
                    None => self.emit_initialize_array_constructor(&context, &mut function)?,
                }
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        if self.is_pruned_runtime() {
            let mut callables = Vec::new();
            for demand in DemandCallable::ALL {
                if let Some(meta) = self.functions.get(&demand.builtin().function_id()).cloned() {
                    let index = self.strings.pooled_string_index(&meta.to_string_value)?;
                    let crate::data::PooledLiteralDomain::Runtime(source) =
                        self.strings.pooled_string_domain(index)?
                    else {
                        return Err(EmitError::unsupported(
                            "demand callable source must belong to runtime string table",
                        ));
                    };
                    let name_idx = self.strings.pooled_string_index(meta.runtime_name())?;
                    let crate::data::PooledLiteralDomain::Runtime(name_source) =
                        self.strings.pooled_string_domain(name_idx)?
                    else {
                        return Err(EmitError::unsupported(
                            "demand callable name must belong to runtime string table",
                        ));
                    };
                    callables.push((
                        demand.slot().gc_index() as i32,
                        source.ordinal() as i32,
                        name_source.ordinal() as i32,
                        meta,
                    ));
                }
            }
            if !callables.is_empty() {
                let matched = schema.reserve_i32_local(&mut function);
                let source_ordinal = schema.reserve_i32_local(&mut function);
                let name_ordinal = schema.reserve_i32_local(&mut function);
                let configurable = schema.reserve_i32_local(&mut function);
                let length_bits = schema.reserve_i64_local(&mut function);
                let code_slot = schema
                    .reserve_gc_local::<ExecutableCode, Nullable>(&mut function)
                    .initialize_null(schema, &mut function);
                matched.set_constant(0, &mut function);
                source_ordinal.set_constant(0, &mut function);
                name_ordinal.set_constant(0, &mut function);
                configurable.set_constant(1, &mut function);
                function.instruction(&Instruction::I64Const(0));
                length_bits.store(&mut function);
                for (slot_index, src_ord, name_ord, meta) in &callables {
                    parameters.slot.load(&mut function);
                    function.instruction(&Instruction::I32Const(*slot_index));
                    function.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, &mut function);
                    matched.set_constant(1, &mut function);
                    source_ordinal.set_constant(*src_ord, &mut function);
                    name_ordinal.set_constant(*name_ord, &mut function);
                    configurable
                        .set_constant(i32::from(meta.length_name_configurable), &mut function);
                    function
                        .instruction(&Instruction::I64Const((meta.length as f64).to_bits() as i64));
                    length_bits.store(&mut function);
                    let code = meta.entry.emit_executable_code(
                        meta.class_element_execution_kind,
                        schema,
                        &mut function,
                    )?;
                    code_slot.replace(code.nullable(), &mut function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                }
                matched.load(&mut function);
                self.open_frame(ControlFrameKind::If, &mut function);
                let fn_proto = schema.reserve_value_local(&mut function);
                fn_proto.set_reference(context.function_prototype(), schema, &mut function);
                let name = schema.reserve_gc_local(&mut function).initialize(
                    schema.resolve_pooled_string_reference(
                        name_ordinal,
                        self.runtime_helper_base()?,
                        &mut function,
                    ),
                    &mut function,
                );
                let header = schema.reserve_gc_local(&mut function).initialize(
                    schema.helper_reference_on_stack(schema.call_helper(
                        crate::runtime_helpers::NativeFunctionAllocateArguments::new(
                            &fn_proto,
                            &name,
                            length_bits,
                            configurable,
                        ),
                        self.runtime_helper_base()?,
                        &mut function,
                    )),
                    &mut function,
                );
                name.clear(&mut function);
                fn_proto.clear(&mut function);
                let code = schema.reserve_gc_local(&mut function).initialize(
                    code_slot
                        .load(schema, &mut function)
                        .require_non_null(&mut function),
                    &mut function,
                );
                let callable = schema.reserve_gc_local(&mut function).initialize(
                    schema.helper_reference_on_stack(schema.call_helper(
                        crate::runtime_helpers::IntrinsicAccessorAllocateArguments::new(
                            &header,
                            &code,
                            &parameters.realm,
                            source_ordinal,
                        ),
                        self.runtime_helper_base()?,
                        &mut function,
                    )),
                    &mut function,
                );
                configurable.load(&mut function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, &mut function);
                schema
                    .struct_type::<OrdinaryObject>()
                    .field(OrdinaryObjectSchema::EXTENSIBLE)
                    .write(&header, GcOperand::boolean(false), schema, &mut function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                let value = schema.reserve_value_local(&mut function);
                value.set_reference(&callable, schema, &mut function);
                self.emit_store_realm_intrinsic_at_gc_index(
                    &parameters.realm,
                    parameters.slot,
                    &value,
                    &mut function,
                );
                value.clear(&mut function);
                callable.clear(&mut function);
                code.clear(&mut function);
                header.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                code_slot.clear(&mut function);
                schema.release_i64_local(length_bits, &mut function);
                for local in [configurable, name_ordinal, source_ordinal, matched] {
                    schema.release_i32_local(local, &mut function);
                }
            }
        } else {
            for demand in DemandCallable::ALL {
                let Some(meta) = self.functions.get(&demand.builtin().function_id()).cloned()
                else {
                    continue;
                };
                parameters.slot.load(&mut function);
                function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                let callable = schema.reserve_gc_local(&mut function).initialize(
                    self.emit_function_value_payload_in_realm(&meta, &context, &mut function)?,
                    &mut function,
                );
                let value = schema.reserve_value_local(&mut function);
                value.set_reference(&callable, schema, &mut function);
                self.emit_store_non_array_realm_intrinsic(
                    &parameters.realm,
                    demand.slot(),
                    &value,
                    &mut function,
                );
                value.clear(&mut function);
                callable.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        if self.is_pruned_runtime() {
            // Share one allocation + store epilogue across all live demand
            // prototypes and namespaces (both layout-backed and plain).
            struct SharedDemandObject {
                slot_index: i32,
                parent_group: i32,
                span: Option<crate::data::RPropertyLayoutSpan>,
            }
            let mut parent_slots: Vec<NonArrayRealmIntrinsicSlot> = Vec::new();
            let mut group_for_parent = |parent: NonArrayRealmIntrinsicSlot| -> i32 {
                if let Some(pos) = parent_slots
                    .iter()
                    .position(|slot| slot.gc_index() == parent.gc_index())
                {
                    pos as i32
                } else {
                    parent_slots.push(parent);
                    (parent_slots.len() - 1) as i32
                }
            };
            let mut layout_entries: Vec<SharedDemandObject> = Vec::new();
            let mut plain_by_parent_group: Vec<(i32, Vec<i32>)> = Vec::new();
            for demand in DemandPrototype::ALL {
                if !crate::builtin_pruning::is_demand_prototype_live(demand, self.functions) {
                    continue;
                }
                let parent_group = group_for_parent(demand.parent_slot());
                let span = match IntrinsicPropertyLayoutId::for_prototype(demand.slot()) {
                    Some(layout) if self.strings.has_intrinsic_property_layout(layout)? => {
                        Some(self.strings.intrinsic_property_layout_span(layout)?)
                    }
                    _ => None,
                };
                if let Some(span) = span {
                    layout_entries.push(SharedDemandObject {
                        slot_index: demand.slot().gc_index() as i32,
                        parent_group,
                        span: Some(span),
                    });
                } else if let Some((_, slots)) = plain_by_parent_group
                    .iter_mut()
                    .find(|(group, _)| *group == parent_group)
                {
                    slots.push(demand.slot().gc_index() as i32);
                } else {
                    plain_by_parent_group
                        .push((parent_group, vec![demand.slot().gc_index() as i32]));
                }
            }
            for demand in DemandNamespace::ALL {
                if !self
                    .strings
                    .has_intrinsic_property_layout(demand.layout())?
                {
                    continue;
                }
                let span = self
                    .strings
                    .intrinsic_property_layout_span(demand.layout())?;
                if span.count() == 0 {
                    continue;
                }
                let parent_group = group_for_parent(NonArrayRealmIntrinsicSlot::ObjectPrototype);
                layout_entries.push(SharedDemandObject {
                    slot_index: demand.slot().gc_index() as i32,
                    parent_group,
                    span: Some(span),
                });
            }
            if !layout_entries.is_empty() || !plain_by_parent_group.is_empty() {
                let matched = schema.reserve_i32_local(&mut function);
                let parent_group_local = schema.reserve_i32_local(&mut function);
                let has_layout = schema.reserve_i32_local(&mut function);
                let addr = schema.reserve_i32_local(&mut function);
                let count = schema.reserve_i32_local(&mut function);
                let group_count = schema.reserve_i32_local(&mut function);
                let index_addr = schema.reserve_i32_local(&mut function);
                let index_mask = schema.reserve_i32_local(&mut function);
                matched.set_constant(0, &mut function);
                parent_group_local.set_constant(0, &mut function);
                has_layout.set_constant(0, &mut function);
                addr.set_constant(0, &mut function);
                count.set_constant(0, &mut function);
                group_count.set_constant(0, &mut function);
                index_addr.set_constant(0, &mut function);
                index_mask.set_constant(0, &mut function);
                for entry in &layout_entries {
                    let span = entry.span.expect("layout entry carries span");
                    parameters.slot.load(&mut function);
                    function.instruction(&Instruction::I32Const(entry.slot_index));
                    function.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, &mut function);
                    matched.set_constant(1, &mut function);
                    parent_group_local.set_constant(entry.parent_group, &mut function);
                    has_layout.set_constant(1, &mut function);
                    addr.set_constant(span.address() as i32, &mut function);
                    count.set_constant(span.count() as i32, &mut function);
                    group_count.set_constant(span.group_count() as i32, &mut function);
                    index_addr.set_constant(span.index_address() as i32, &mut function);
                    index_mask.set_constant(
                        span.index_capacity().saturating_sub(1) as i32,
                        &mut function,
                    );
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                }
                for (group, slots) in &plain_by_parent_group {
                    for (i, &slot_index) in slots.iter().enumerate() {
                        parameters.slot.load(&mut function);
                        function.instruction(&Instruction::I32Const(slot_index));
                        function.instruction(&Instruction::I32Eq);
                        if i != 0 {
                            function.instruction(&Instruction::I32Or);
                        }
                    }
                    self.open_frame(ControlFrameKind::If, &mut function);
                    matched.set_constant(1, &mut function);
                    parent_group_local.set_constant(*group, &mut function);
                    self.pop_control(ControlFrameKind::If);
                    function.instruction(&Instruction::End);
                }
                matched.load(&mut function);
                self.open_frame(ControlFrameKind::If, &mut function);
                let parent = schema.reserve_value_local(&mut function);
                parent.set_undefined(&mut function);
                if parent_slots.len() == 1 {
                    self.emit_load_non_array_realm_intrinsic(
                        &parameters.realm,
                        parent_slots[0],
                        &parent,
                        &mut function,
                    );
                } else {
                    for (group, &parent_slot) in parent_slots.iter().enumerate() {
                        parent_group_local.load(&mut function);
                        function.instruction(&Instruction::I32Const(group as i32));
                        function.instruction(&Instruction::I32Eq);
                        self.open_frame(ControlFrameKind::If, &mut function);
                        self.emit_load_non_array_realm_intrinsic(
                            &parameters.realm,
                            parent_slot,
                            &parent,
                            &mut function,
                        );
                        self.pop_control(ControlFrameKind::If);
                        function.instruction(&Instruction::End);
                    }
                }
                let header = schema
                    .reserve_gc_local::<OrdinaryObject, Nullable>(&mut function)
                    .initialize_null(schema, &mut function);
                has_layout.load(&mut function);
                self.open_frame(ControlFrameKind::If, &mut function);
                let properties = schema.reserve_gc_local(&mut function).initialize(
                    schema.struct_type::<IntrinsicPropertyStorage>().construct(
                        (
                            GcOperand::reference(&parameters.realm, schema),
                            GcOperand::i32_local(addr),
                            GcOperand::i32_local(count),
                            GcOperand::i32_local(group_count),
                            GcOperand::i32_local(index_addr),
                            GcOperand::i32_local(index_mask),
                            GcOperand::null(schema),
                        ),
                        &mut function,
                    ),
                    &mut function,
                );
                let storage = schema.reserve_gc_local(&mut function).initialize(
                    properties.load(schema, &mut function).upcast(),
                    &mut function,
                );
                let mutable = schema.reserve_i32_local(&mut function);
                mutable.set_constant(0, &mut function);
                header.replace(
                    self.emit_alloc_object_header_with_storage(
                        &parent,
                        mutable,
                        &storage,
                        &mut function,
                    )
                    .nullable(),
                    &mut function,
                );
                schema.release_i32_local(mutable, &mut function);
                storage.clear(&mut function);
                properties.clear(&mut function);
                function.instruction(&Instruction::Else);
                header.replace(
                    self.emit_alloc_plain_object_with_prototype(Some(&parent), &mut function)?
                        .nullable(),
                    &mut function,
                );
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                let object = schema.reserve_gc_local(&mut function).initialize(
                    header
                        .load(schema, &mut function)
                        .require_non_null(&mut function),
                    &mut function,
                );
                let value = schema.reserve_value_local(&mut function);
                value.set_reference(&object, schema, &mut function);
                self.emit_store_realm_intrinsic_at_gc_index(
                    &parameters.realm,
                    parameters.slot,
                    &value,
                    &mut function,
                );
                value.clear(&mut function);
                object.clear(&mut function);
                header.clear(&mut function);
                parent.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                for local in [
                    index_mask,
                    index_addr,
                    group_count,
                    count,
                    addr,
                    has_layout,
                    parent_group_local,
                    matched,
                ] {
                    schema.release_i32_local(local, &mut function);
                }
            }
        } else {
            for demand in DemandPrototype::ALL {
                parameters.slot.load(&mut function);
                function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                let parent = schema.reserve_value_local(&mut function);
                self.emit_load_non_array_realm_intrinsic(
                    &parameters.realm,
                    demand.parent_slot(),
                    &parent,
                    &mut function,
                );
                self.emit_bootstrap_plain_prototype(
                    &context,
                    demand.slot(),
                    &parent,
                    &mut function,
                )?;
                parent.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        if self.is_pruned_runtime()
            && !self
                .strings
                .has_intrinsic_property_layout(IntrinsicPropertyLayoutId::NumberPrototype)?
            && !self
                .strings
                .has_intrinsic_property_layout(IntrinsicPropertyLayoutId::BooleanPrototype)?
        {
            // Share one plain boxed-prototype allocation body for both Number.prototype and Boolean.prototype.
            parameters.slot.load(&mut function);
            function.instruction(&Instruction::I32Const(
                DemandBoxedPrototype::Number.slot().gc_index() as i32,
            ));
            function.instruction(&Instruction::I32Eq);
            parameters.slot.load(&mut function);
            function.instruction(&Instruction::I32Const(
                DemandBoxedPrototype::Boolean.slot().gc_index() as i32,
            ));
            function.instruction(&Instruction::I32Eq);
            function.instruction(&Instruction::I32Or);
            self.open_frame(ControlFrameKind::If, &mut function);
            let parent = schema.reserve_value_local(&mut function);
            self.emit_load_non_array_realm_intrinsic(
                &parameters.realm,
                NonArrayRealmIntrinsicSlot::ObjectPrototype,
                &parent,
                &mut function,
            );
            let primitive = schema.reserve_value_local(&mut function);
            parameters.slot.load(&mut function);
            function.instruction(&Instruction::I32Const(
                DemandBoxedPrototype::Number.slot().gc_index() as i32,
            ));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, &mut function);
            primitive.set_scalar(ScalarValue::NumberBits(0), &mut function);
            function.instruction(&Instruction::Else);
            primitive.set_scalar(ScalarValue::Boolean(false), &mut function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            let prototype = self.emit_bootstrap_boxed_prototype(
                &context,
                DemandBoxedPrototype::Number.slot(),
                &parent,
                &primitive,
                &mut function,
            )?;
            let proto_value = schema.reserve_value_local(&mut function);
            proto_value.set_reference(&prototype, schema, &mut function);
            self.emit_store_realm_intrinsic_at_gc_index(
                &parameters.realm,
                parameters.slot,
                &proto_value,
                &mut function,
            );
            proto_value.clear(&mut function);
            prototype.clear(&mut function);
            primitive.clear(&mut function);
            parent.clear(&mut function);
            function.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        } else {
            for demand in DemandBoxedPrototype::ALL {
                parameters.slot.load(&mut function);
                function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                let parent = schema.reserve_value_local(&mut function);
                self.emit_load_non_array_realm_intrinsic(
                    &parameters.realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    &parent,
                    &mut function,
                );
                let primitive = schema.reserve_value_local(&mut function);
                match demand {
                    DemandBoxedPrototype::Number => {
                        primitive.set_scalar(ScalarValue::NumberBits(0), &mut function);
                    }
                    DemandBoxedPrototype::Boolean => {
                        primitive.set_scalar(ScalarValue::Boolean(false), &mut function);
                    }
                }
                let prototype = self.emit_bootstrap_boxed_prototype(
                    &context,
                    demand.slot(),
                    &parent,
                    &primitive,
                    &mut function,
                )?;
                self.emit_publish_bootstrap_boxed_prototype(
                    &parameters.realm,
                    demand.slot(),
                    prototype,
                    &mut function,
                );
                primitive.clear(&mut function);
                parent.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        for demand in DemandDynamicFunction::ALL {
            if self
                .functions
                .get(&demand.builtin().function_id())
                .is_none()
            {
                continue;
            }
            parameters.slot.load(&mut function);
            function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, &mut function);
            self.emit_bootstrap_dynamic_function_intrinsic(
                demand.builtin(),
                demand.prototype_slot(),
                demand.slot(),
                &context,
                &mut function,
            )?;
            function.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        for demand in DemandHostFunction::ALL {
            if self
                .functions
                .get(&demand.builtin().function_id())
                .is_none()
            {
                continue;
            }
            parameters.slot.load(&mut function);
            function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, &mut function);
            let callable = self.emit_intrinsic_canonical_host_callable(
                demand.builtin(),
                &context,
                &mut function,
            )?;
            callable.clear(&mut function);
            function.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        if !self.is_pruned_runtime() {
            for demand in DemandNamespace::ALL {
                if !(self.runtime_bootstrap_plan.full_standard_globals
                    || self
                        .strings
                        .has_intrinsic_property_layout(demand.layout())?)
                {
                    continue;
                }
                parameters.slot.load(&mut function);
                function.instruction(&Instruction::I32Const(demand.slot().gc_index() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, &mut function);
                let object_prototype = schema.reserve_value_local(&mut function);
                self.emit_load_non_array_realm_intrinsic(
                    &parameters.realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    &object_prototype,
                    &mut function,
                );
                let namespace = match demand {
                    DemandNamespace::Reflect => {
                        self.init_reflect_object(&context, &object_prototype, &mut function)?
                    }
                    DemandNamespace::Math => {
                        self.init_math_object(&context, &object_prototype, &mut function)?
                    }
                    DemandNamespace::Json => {
                        self.init_json_object(&context, &object_prototype, &mut function)?
                    }
                    DemandNamespace::Atomics => {
                        self.init_atomics_object(&context, &object_prototype, &mut function)?
                    }
                };
                self.emit_store_non_array_realm_intrinsic(
                    &parameters.realm,
                    demand.slot(),
                    &namespace,
                    &mut function,
                );
                namespace.clear(&mut function);
                object_prototype.clear(&mut function);
                function.instruction(&Instruction::Return);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        // The slot operand is a closed compiler-owned domain.
        function.instruction(&Instruction::Unreachable);
        self.release_realm_function_materialization_context(context, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// The recipe a property publishes at its original position and
    /// attributes. Its first semantic read performs the canonical read.
    pub(super) fn emit_deferred_demand_recipe_value(
        &mut self,
        demand: DemandGlobalRecipe,
        realm: &RealmFunctionMaterializationContext,
        function: &mut Function,
    ) -> Result<GcLocal<PropertyValue>, EmitError> {
        let schema = self.runtime_schema();
        let recipe = schema.reserve_gc_local(function).initialize(
            schema.struct_type::<DeferredDemandConstructor>().construct(
                (
                    GcOperand::reference(realm.realm(), schema),
                    GcOperand::constant(demand),
                ),
                function,
            ),
            function,
        );
        let deferred = schema
            .reserve_gc_local(function)
            .initialize(recipe.load(schema, function).upcast(), function);
        recipe.clear(function);
        Ok(deferred)
    }
}
