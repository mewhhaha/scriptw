//! A validated literal plan owns creation of its fresh ordinary object.
//!
//! Static distinct data fields cannot reject definition on that object. Their
//! values still run through ordinary expression/throw emission in source order;
//! compact values or the shared append kernel own private publication.
use super::*;
use crate::gc_types::*;
use std::collections::BTreeSet;

const MAX_PLAIN_DATA_FIELDS: usize = 64;
pub(crate) const MAX_COMPACT_DATA_FIELDS: usize = 16;
const DIRECT_ARRAY_COMPACT_FIELDS: usize = 5;

struct PlainDataField<'ir> {
    key: &'ir str,
    value: &'ir TypedExpr,
}

struct PlainDataLiteral<'ir> {
    fields: Vec<PlainDataField<'ir>>,
    prototype: PlainDataPrototype,
}

#[derive(Clone, Copy)]
enum PlainDataPrototype {
    Object,
    Null,
}

impl PlainDataPrototype {
    /// A literal's prototype is either null or the defining Realm's intrinsic
    /// ordinary object. Read that exact layout once at the construction site.
    fn reference(
        self,
        builder: &mut FunctionBuilder<'_>,
        f: &mut Function,
    ) -> GcLocal<JavaScriptObject, Nullable> {
        let schema = builder.runtime_schema();
        let slot = schema.reserve_gc_local(f);
        match self {
            Self::Null => slot.initialize_null(schema, f),
            Self::Object => {
                // ObjectPrototype is eagerly initialized at Realm birth, so
                // stack-chain context/environment -> Realm -> intrinsics ->
                // ObjectPrototype -> OrdinaryObject without intermediate locals.
                let realm = if let Some(context) = builder
                    .body_entry_locals()
                    .and_then(|entry| entry.function_context())
                {
                    schema
                        .field(FunctionContextSchema::REALM)
                        .read(context, schema, f)
                        .reference()
                } else {
                    f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                        schema.reference_type::<RealmRecord>(GcNullability::NonNullable),
                    ))));
                    let defining_realm = schema
                        .struct_type::<Environment>()
                        .field(EnvironmentSchema::DEFINING_REALM);
                    let _ = defining_realm
                        .read(builder.current_environment(), schema, f)
                        .reference();
                    f.instruction(&Instruction::BrOnNonNull(0));
                    let environment = builder.emit_source_global_environment_to_local(f);
                    let realm = defining_realm
                        .read(&environment, schema, f)
                        .reference()
                        .require_non_null(f);
                    environment.clear(f);
                    f.instruction(&Instruction::End);
                    realm
                };
                let intrinsics = schema
                    .field(RealmRecordSchema::INTRINSICS)
                    .read_top(realm, f)
                    .reference();
                let stored = schema
                    .array_type::<IntrinsicTable>()
                    .read_top(
                        intrinsics,
                        GcIndex::Constant(NonArrayRealmIntrinsicSlot::ObjectPrototype.gc_index()),
                        f,
                    )
                    .reference();
                let reference = schema
                    .field(StoredValueSchema::REFERENCE)
                    .read_top(stored, f)
                    .cast_reference::<OrdinaryObject>(schema, f)
                    .upcast()
                    .nullable();
                slot.initialize(reference, f)
            }
        }
    }

    fn emit(self, builder: &mut FunctionBuilder<'_>, prototype: &ValueLocals, f: &mut Function) {
        match self {
            Self::Object => builder.emit_source_literal_prototype_to_value(
                crate::environments::global_environment::SourceLiteralPrototype::Object,
                prototype,
                f,
            ),
            Self::Null => prototype.set_scalar(ScalarValue::Null, f),
        }
    }
}

impl<'ir> PlainDataLiteral<'ir> {
    fn validate(properties: &'ir [ObjectPropertyIr]) -> Option<Self> {
        let mut keys = BTreeSet::new();
        let mut fields = Vec::with_capacity(properties.len().min(MAX_PLAIN_DATA_FIELDS));
        let mut prototype = PlainDataPrototype::Object;
        for property in properties {
            match property {
                ObjectPropertyIr::Data { key, value, .. } => {
                    if fields.len() == MAX_PLAIN_DATA_FIELDS || !keys.insert(key.as_str()) {
                        return None;
                    }
                    fields.push(PlainDataField { key, value });
                }
                ObjectPropertyIr::PrototypeSetter { value }
                    if matches!(prototype, PlainDataPrototype::Object)
                        && matches!(value.expr, ExprIr::Null) =>
                {
                    prototype = PlainDataPrototype::Null;
                }
                ObjectPropertyIr::PrototypeSetter { .. }
                | ObjectPropertyIr::Spread { .. }
                | ObjectPropertyIr::NonEnumerableData { .. }
                | ObjectPropertyIr::ComputedData { .. }
                | ObjectPropertyIr::ComputedMethod { .. }
                | ObjectPropertyIr::ComputedGetter { .. }
                | ObjectPropertyIr::ComputedSetter { .. }
                | ObjectPropertyIr::Method { .. }
                | ObjectPropertyIr::Getter { .. }
                | ObjectPropertyIr::Setter { .. } => return None,
            }
        }
        Some(Self { fields, prototype })
    }

    fn emit(
        self,
        builder: &mut FunctionBuilder<'_>,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // Null-prototype literals are often option or state records. Admit
        // their full stable key set using the same bound as shape transitions.
        let compact_limit = match self.prototype {
            PlainDataPrototype::Object => MAX_COMPACT_DATA_FIELDS,
            PlainDataPrototype::Null => super::MAX_COMPACT_SHAPE_KEYS as usize,
        };
        if !self.fields.is_empty()
            && self.fields.len() <= compact_limit
            && builder.has_source_execution_environment()
        {
            return self.emit_compact(builder, output, function);
        }
        let schema = builder.runtime_schema();
        if self.fields.is_empty()
            && builder.has_source_execution_environment()
            && !builder.in_builtin_fallback_region()
        {
            let prototype = self.prototype.reference(builder, function);
            let shape = schema
                .reserve_non_null_gc_local(function)
                .initialize(schema.empty_compact_shape(function), function);
            output
                .tag()
                .set_constant(WasmRuntimeValueTag::Object as i32, function);
            output.scalar().set_constant(0, function);
            let _ = builder.emit_alloc_inline_compact_object_with_prototype_reference(
                &prototype,
                &shape,
                &[None, None, None, None],
                function,
            );
            output.reference().store(function);
            shape.clear(function);
            prototype.clear(function);
            return Ok(());
        }
        let prototype = schema.reserve_value_local(function);
        self.prototype.emit(builder, &prototype, function);
        // No existing object can enter this path. The private fresh object has
        // no exposure before publication and every admitted field is new. An
        // empty literal starts compact so later plain data adds stay shaped.
        let object = schema.reserve_gc_local(function).initialize(
            if self.fields.is_empty() {
                builder.emit_alloc_compact_object_with_prototype(&prototype, function)?
            } else {
                builder.emit_alloc_plain_object_with_prototype(Some(&prototype), function)?
            },
            function,
        );
        let value = schema.reserve_value_local(function);
        for field in self.fields {
            let name = schema.reserve_gc_local(function).initialize(
                builder.emit_interned_string_reference(field.key, function)?,
                function,
            );
            let key = PropertyKeyLocals::from_string(schema, &name, function);
            name.clear(function);
            builder.compile_expr_to_value(field.value, &value, function)?;
            builder.emit_propagate_current_throw_if_needed(function);
            builder.emit_object_append_data_property_with_flags(
                &object, &key, &value, true, true, true, function,
            )?;
            key.clear(function);
        }
        output.set_reference(&object, schema, function);
        value.clear(function);
        object.clear(function);
        prototype.clear(function);
        Ok(())
    }
    fn emit_compact(
        self,
        builder: &mut FunctionBuilder<'_>,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = builder.runtime_schema();
        let names: Vec<&str> = self.fields.iter().map(|field| field.key).collect();
        let cold = builder.in_builtin_fallback_region() || builder.compact_source_operations();
        if !cold && self.fields.len() <= DIRECT_ARRAY_COMPACT_FIELDS {
            // Evaluate every field value in source order before publishing
            // the complete record. The fresh header cannot escape during evaluation.
            let mut packed_slots = Vec::with_capacity(self.fields.len());
            for field in self.fields {
                let slot = schema.reserve_eqref_local(f);
                builder.emit_compile_expr_to_packed_eq(field.value, &slot, f)?;
                packed_slots.push(slot);
            }
            // The shape lookup is private. Resolve it after the field expressions
            // so their calls do not keep another live GC reference on the stack.
            let shape = builder.emit_compact_literal_shape(&names, f)?;
            let prototype = self.prototype.reference(builder, f);
            output
                .tag()
                .set_constant(WasmRuntimeValueTag::Object as i32, f);
            output.scalar().set_constant(0, f);
            if packed_slots.len() <= super::compact_data::INLINE_COMPACT_FIELDS {
                let slots = [
                    packed_slots.first(),
                    packed_slots.get(1),
                    packed_slots.get(2),
                    packed_slots.get(3),
                ];
                let _ = builder.emit_alloc_inline_compact_object_with_prototype_reference(
                    &prototype, &shape, &slots, f,
                );
                output.reference().store(f);
            } else {
                let table = schema.reserve_non_null_gc_local(f).initialize(
                    schema
                        .array_type::<PackedValueTable>()
                        .fixed(packed_slots.iter().map(GcOperand::eq_reference), f),
                    f,
                );
                let array = schema.struct_type::<ArrayCompactDataStorage>().construct(
                    (
                        GcOperand::reference(&shape, schema),
                        GcOperand::reference(&table, schema),
                    ),
                    f,
                );
                let base = schema
                    .reserve_non_null_gc_local(f)
                    .initialize(array.upcast(), f);
                let _ = builder.emit_alloc_object_header_with_prototype_reference(
                    &prototype,
                    GcOperand::boolean(false),
                    &base,
                    f,
                );
                output.reference().store(f);
                base.clear(f);
                table.clear(f);
            }
            prototype.clear(f);
            for slot in packed_slots.into_iter().rev() {
                slot.release(f);
            }
            shape.clear(f);
            return Ok(());
        }
        let shape = builder.emit_compact_literal_shape(&names, f)?;
        let prototype = schema.reserve_value_local(f);
        self.prototype.emit(builder, &prototype, f);
        // The compact allocator owns the fresh header; no generic descriptor
        // operation can accidentally redefine an existing object's properties.
        let object_reference = schema.helper_reference_on_stack(schema.call_helper(
            crate::runtime_helpers::CompactLiteralAllocateArguments::new(&prototype, &shape),
            builder.runtime_helper_base()?,
            f,
        ));
        let object = schema
            .reserve_non_null_gc_local(f)
            .initialize(object_reference, f);
        let value = schema.reserve_value_local(f);
        if !cold {
            // Hot literals with >5 fields always have ArrayCompactDataStorage
            // allocated by CompactLiteralAllocate. Write directly into VALUES.
            let array = schema.reserve_non_null_gc_local(f).initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&object, schema, f)
                    .reference()
                    .cast_subtype::<ArrayCompactDataStorage>(schema, f),
                f,
            );
            let values_table = schema.reserve_non_null_gc_local(f).initialize(
                schema
                    .field(ArrayCompactDataStorageSchema::VALUES)
                    .read(&array, schema, f)
                    .reference(),
                f,
            );
            array.clear(f);
            let packed = schema.reserve_eqref_local(f);
            for (index, field) in self.fields.into_iter().enumerate() {
                builder.emit_compile_expr_to_packed_eq(field.value, &packed, f)?;
                schema.array_type::<PackedValueTable>().write(
                    &values_table,
                    GcIndex::Constant(index as u32),
                    GcOperand::eq_reference(&packed),
                    schema,
                    f,
                );
            }
            packed.release(f);
            values_table.clear(f);
        } else {
            let slot = schema.reserve_i32_local(f);
            for (index, field) in self.fields.into_iter().enumerate() {
                builder.compile_expr_to_value(field.value, &value, f)?;
                builder.emit_propagate_current_throw_if_needed(f);
                slot.set_constant(index as i32, f);
                builder.emit_compact_value_store(&object, slot, &value, f)?;
            }
            schema.release_i32_local(slot, f);
        }
        output.set_reference(&object, schema, f);
        value.clear(f);
        object.clear(f);
        prototype.clear(f);
        shape.clear(f);
        Ok(())
    }
}

impl FunctionBuilder<'_> {
    pub(super) fn try_compile_plain_data_literal(
        &mut self,
        properties: &[ObjectPropertyIr],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some(plan) = PlainDataLiteral::validate(properties) else {
            return Ok(false);
        };
        plan.emit(self, output, function)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

    #[test]
    fn guarded_and_fallback_literals_use_their_respective_compact_storage_paths() {
        let source = parse(
            "function make(v) {
                var n = Math.imul(v, 3) + 1;
                var small = { __proto__: null, a: v, b: n };
                var five = { a: small, b: v, c: n, d: small, e: n };
                var large = { a: five, b: v, c: small, d: five, e: n, f: v };
                return large;
            } make(globalThis.value);",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&source)).unwrap();
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(&artifact.bytes)
            .unwrap();
        let types = RuntimeModuleTypes::register(crate::tests::standalone_kind()).finalize_globals(
            GlobalLedger::new(),
            false,
            0,
        );
        let schema = types.globals().schema();
        let index = |ty: wasm_encoder::RefType| match ty.heap_type {
            wasm_encoder::HeapType::Concrete(index) => index,
            _ => panic!("expected a registered GC type"),
        };
        let ordinary = index(schema.reference_type::<OrdinaryObject>(GcNullability::NonNullable));
        let array =
            index(schema.reference_type::<ArrayCompactDataStorage>(GcNullability::NonNullable));
        let packed_values =
            index(schema.reference_type::<PackedValueTable>(GcNullability::NonNullable));
        let function_types: Vec<_> = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(&artifact.bytes)
            .find_map(|payload| match payload.unwrap() {
                Payload::ImportSection(imports) => Some(imports),
                _ => None,
            })
            .unwrap()
            .into_imports()
            .filter_map(|import| match import.unwrap().ty {
                wasmparser::TypeRef::Func(ty) | wasmparser::TypeRef::FuncExact(ty) => Some(ty),
                _ => None,
            })
            .collect();
        let import = |helper: crate::runtime_helpers::RuntimeHelperId| {
            function_types
                .iter()
                .position(|ty| *ty == helper.type_index())
                .unwrap() as u32
        };
        let allocate = import(crate::runtime_helpers::RuntimeHelperId::CompactLiteralAllocate);
        let store = import(crate::runtime_helpers::RuntimeHelperId::CompactDataStore);
        let bodies = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(&artifact.bytes)
            .filter_map(|payload| match payload.unwrap() {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            });
        let mut seen = [false; 2];
        for (function, body) in artifact.function_sizes.iter().zip(bodies) {
            if !function.name.starts_with("js::make#") {
                continue;
            }
            let cold = function.name.ends_with("$builtin-fallback");
            let mut allocations = 0;
            let mut shared_stores = 0;
            let mut ordinary_birth = 0;
            let mut array_birth = 0;
            let mut packed_stores = 0;
            for op in body.get_operators_reader().unwrap() {
                match op.unwrap() {
                    Operator::Call { function_index } if function_index == allocate => {
                        allocations += 1
                    }
                    Operator::Call { function_index } if function_index == store => {
                        shared_stores += 1
                    }
                    Operator::StructNew { struct_type_index } if struct_type_index == ordinary => {
                        ordinary_birth += 1
                    }
                    Operator::StructNew { struct_type_index } if struct_type_index == array => {
                        array_birth += 1
                    }
                    Operator::ArraySet { array_type_index }
                        if array_type_index == packed_values =>
                    {
                        packed_stores += 1
                    }
                    _ => {}
                }
            }
            assert_eq!(
                (
                    allocations,
                    shared_stores,
                    ordinary_birth,
                    array_birth,
                    packed_stores
                ),
                if cold {
                    (3, 13, 0, 0, 0)
                } else {
                    (1, 0, 2, 1, 6)
                }
            );
            seen[usize::from(cold)] = true;
        }
        assert_eq!(seen, [true, true]);
    }
}
