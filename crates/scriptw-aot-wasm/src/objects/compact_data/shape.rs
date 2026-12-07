use super::*;

impl FunctionBuilder<'_> {
    /// One lazy shape root per ordered literal layout and physical
    /// ProgramInstance. Keys and attributes are immutable; values and prototypes
    /// remain owned by each fresh object.
    pub(in crate::objects) fn emit_compact_literal_shape(
        &mut self,
        names: &[&str],
        f: &mut Function,
    ) -> Result<GcLocal<CompactDataShape>, EmitError> {
        let attributes = super::transition::default_data_attributes();
        let site = self
            .next_program_site(crate::emit::ProgramSiteKind::CompactShape { names, attributes })?;
        let schema = self.runtime_schema();
        let GcIndex::Constant(id) = site.index() else {
            unreachable!("registered literal shapes have static site IDs")
        };

        let cached_global = if self.functions.allows_cached_executable_code_globals() {
            let position = self.functions.cached_compact_shape_site(id)?;
            Some(schema.site_record_global::<CompactDataShape>(position)?)
        } else {
            None
        };

        let output = schema.reference_type::<CompactDataShape>(GcNullability::NonNullable);
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(output))));
        if let Some(shape_global) = cached_global {
            let _ = shape_global.load(schema, f);
            f.likely(&Instruction::BrOnNonNull(0));
            f.rarely_reached();
        } else {
            // Read the same 64-slot pages that ProgramInstance::compact_shapes
            // grows on a miss for reusable NativeFactory templates (empty GlobalSection).
            f.instruction(&Instruction::Block(BlockType::Empty));
            let miss = f.label_depth();
            let directory = schema.array_type::<CompactShapePageTable>();
            let pages = schema
                .field(ProgramInstanceSchema::COMPACT_SHAPES)
                .read_top(self.current_program().reference(schema, f), f)
                .reference()
                .non_null_or_branch(miss, f);
            let page_number = id >> 6;
            let page_index = GcIndex::Constant(page_number);
            // A published directory always holds at least one page slot. Only
            // later pages need a length guard before probing the leaf.
            let page = if page_number == 0 {
                directory.read_top(pages, page_index, f)
            } else {
                let pages = schema.reserve_non_null_gc_local(f).initialize(pages, f);
                // `initialize` + `length` fuses to `local.tee`.
                directory.length(&pages, schema, f);
                page_index.emit(f);
                f.instruction(&Instruction::I32LeU);
                f.branch_if_to_label(miss);
                let page = directory.read(&pages, page_index, schema, f);
                pages.clear(f);
                page
            }
            .reference()
            .non_null_or_branch(miss, f);
            let _ = schema.array_type::<CompactShapeTable>().read_top(
                page,
                GcIndex::Constant(id & 63),
                f,
            );
            f.likely(&Instruction::BrOnNonNull(1));
            f.instruction(&Instruction::End);
        }

        // A P data segment would bury ordinals outside the native template's
        // relocation ledger. array.new_fixed preserves each P index as a
        // declared operand. Negative entries select R's stable literal prefix.
        let mut words = Vec::with_capacity(names.len());
        for name in names {
            let index = self.strings.pooled_string_index(name)?;
            words.push(match self.strings.pooled_string_domain(index)? {
                crate::data::PooledLiteralDomain::Program(index) => {
                    GcOperand::program_literal_index(index)
                }
                crate::data::PooledLiteralDomain::Runtime(index) => {
                    GcOperand::i32(!(index.ordinal() as i32))
                }
            });
        }
        let ordinals = schema.reserve_non_null_gc_local(f).initialize(
            schema.array_type::<OrdinaryPropertyIndex>().fixed(words, f),
            f,
        );
        let (ordered, lacks_to_json) = literal_shape_flags(names);
        let made = schema.call_helper(
            crate::runtime_helpers::CompactDataShapeResolveArguments::new(
                self.current_program(),
                site.index(),
                &ordinals,
                GcIndex::Constant(u32::from(ordered)),
                GcIndex::Constant(u32::from(lacks_to_json)),
            ),
            self.runtime_helper_base()?,
            f,
        );
        let shape = schema.helper_reference_on_stack(made);
        ordinals.clear(f);
        let result = if let Some(shape_global) = cached_global {
            let resolved = schema.reserve_non_null_gc_local(f).initialize(shape, f);
            shape_global.store(resolved.load(schema, f), f);
            let stack = resolved.load(schema, f);
            resolved.clear(f);
            stack
        } else {
            shape
        };
        f.instruction(&Instruction::End);
        Ok(schema.reserve_non_null_gc_local(f).initialize(result, f))
    }

    pub(crate) fn compile_compact_data_shape_resolve_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::CompactDataShapeResolve);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CompactDataShapeResolveParameters>(&mut f);
        let schema = self.runtime_schema();
        let keys = self.emit_literal_shape_keys(&p.ordinals, &mut f)?;
        let attributes = super::transition::default_data_attributes();
        let shape = schema.reserve_gc_local(&mut f).initialize(
            schema
                .struct_type::<CompactDataShape>()
                .construct_with_key_cache(
                    (
                        GcOperand::reference(&keys, schema),
                        GcOperand::descriptor_word(attributes),
                        GcOperand::boolean_local(p.own_keys_ordered),
                        GcOperand::boolean_local(p.lacks_to_json),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                    ),
                    &mut f,
                ),
            &mut f,
        );
        keys.clear(&mut f);
        let (table, slot) = self
            .current_program()
            .compact_shapes(p.site, schema, &mut f);
        schema.array_type::<CompactShapeTable>().write(
            &table,
            slot,
            GcOperand::nullable_reference(&shape, schema),
            schema,
            &mut f,
        );
        table.clear(&mut f);
        schema.release_i32_local(slot, &mut f);
        let _ = shape.load(schema, &mut f);
        shape.clear(&mut f);
        self.clear_entry_program(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_literal_shape_keys(
        &mut self,
        ordinals: &GcLocal<OrdinaryPropertyIndex>,
        f: &mut Function,
    ) -> Result<GcLocal<CompactShapeKeys>, EmitError> {
        let schema = self.runtime_schema();
        let keys = schema
            .reserve_gc_local(f)
            .initialize(schema.array_type::<CompactShapeKeys>().fixed([], f), f);
        let index = schema.reserve_i32_local(f);
        let count = schema.reserve_i32_local(f);
        let ordinal = schema.reserve_i32_local(f);
        index.set_constant(0, f);
        schema
            .array_type::<OrdinaryPropertyIndex>()
            .length(ordinals, schema, f);
        count.store(f);
        // The literal planner bounds this primitive metadata loop to 64 keys.
        // Shape publication cannot suspend or execute JavaScript.
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        f.instruction(&Instruction::Loop(BlockType::Empty));
        let next = f.label_depth();
        index.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eq);
        f.branch_if_to_label(done);
        schema
            .array_type::<OrdinaryPropertyIndex>()
            .read(ordinals, index, schema, f)
            .store(ordinal, f);

        let key = schema
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(schema, f);
        ordinal.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.open_frame(ControlFrameKind::If, f);
        ordinal.load(f);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Xor);
        ordinal.store(f);
        let literal =
            schema.read_pooled_string_reference(ordinal.into(), self.runtime_helper_base()?, f);
        key.replace(literal.nullable(), f);
        f.instruction(&Instruction::Else);
        self.emit_program_hook_dispatch::<ProgramLiteralResolveHook>(
            |_, hook, f| {
                let literal = schema.call_hook(
                    hook,
                    crate::runtime_helpers::ProgramLiteralResolveArguments::new(ordinal),
                    f,
                );
                key.replace(schema.helper_reference_on_stack(literal).nullable(), f);
                Ok(())
            },
            |_, f| {
                f.instruction(&Instruction::Unreachable);
                Ok(())
            },
            f,
        )?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let name = schema
            .reserve_gc_local(f)
            .initialize(key.load(schema, f).require_non_null(f), f);
        key.clear(f);
        self.emit_prepare_compact_key_hash(&name, f);
        let extended =
            schema.compact_shape_keys_extended(schema.reserve_gc_local(f), &keys, index, &name, f);
        keys.replace(extended.load(schema, f), f);
        extended.clear(f);
        name.clear(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        f.branch_to_label(next);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        for local in [ordinal, count, index] {
            schema.release_i32_local(local, f);
        }
        Ok(keys)
    }

    pub(crate) fn compile_compact_literal_allocate_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::CompactLiteralAllocate);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CompactLiteralAllocateParameters>(&mut f);
        let schema = self.runtime_schema();
        let keys = schema.reserve_gc_local(&mut f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(&p.shape, schema, &mut f)
                .reference(),
            &mut f,
        );
        let length = schema.reserve_i32_local(&mut f);
        schema
            .array_type::<CompactShapeKeys>()
            .length(&keys, schema, &mut f);
        length.store(&mut f);
        let selected = schema
            .reserve_gc_local::<CompactDataStorage, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        // Unsigned (length - 1) < 2 admits exactly one or two keys, including
        // rejection of the wrapping zero-key case. Larger shapes keep SoA.
        length.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(super::INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        let undefined = WasmRuntimeValueTag::Undefined as i32;
        let all_undefined = undefined | (undefined << 8) | (undefined << 16) | (undefined << 24);
        let inline = schema.reserve_gc_local(&mut f).initialize(
            schema.struct_type::<InlineCompactDataStorage>().construct(
                (
                    GcOperand::reference(&p.shape, schema),
                    GcOperand::i32(all_undefined),
                    GcOperand::i64(0),
                    GcOperand::i64(0),
                    GcOperand::i64(0),
                    GcOperand::i64(0),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                ),
                &mut f,
            ),
            &mut f,
        );
        selected.replace(
            inline
                .load(schema, &mut f)
                .upcast::<CompactDataStorage>()
                .nullable(),
            &mut f,
        );
        inline.clear(&mut f);
        f.instruction(&Instruction::Else);
        let tags = schema.reserve_gc_local(&mut f).initialize(
            schema.array_type::<CompactTagArray>().filled(
                GcOperand::i32(WasmRuntimeValueTag::Undefined as i32),
                length,
                &mut f,
            ),
            &mut f,
        );
        let array = schema.reserve_gc_local(&mut f).initialize(
            schema.struct_type::<ArrayCompactDataStorage>().construct(
                (
                    GcOperand::reference(&p.shape, schema),
                    GcOperand::reference(&tags, schema),
                    GcOperand::null(schema),
                    GcOperand::null(schema),
                ),
                &mut f,
            ),
            &mut f,
        );
        selected.replace(
            array
                .load(schema, &mut f)
                .upcast::<CompactDataStorage>()
                .nullable(),
            &mut f,
        );
        array.clear(&mut f);
        tags.clear(&mut f);
        f.instruction(&Instruction::End);
        let compact = schema.reserve_gc_local(&mut f).initialize(
            selected.load(schema, &mut f).require_non_null(&mut f),
            &mut f,
        );
        selected.clear(&mut f);
        let base = schema
            .reserve_gc_local(&mut f)
            .initialize(compact.load(schema, &mut f).upcast(), &mut f);
        let mutable = schema.reserve_i32_local(&mut f);
        f.instruction(&Instruction::I32Const(0));
        mutable.store(&mut f);
        let object =
            self.emit_alloc_object_header_with_storage(&p.prototype, mutable, &base, &mut f);
        base.clear(&mut f);
        compact.clear(&mut f);
        keys.clear(&mut f);
        schema.release_i32_local(mutable, &mut f);
        schema.release_i32_local(length, &mut f);
        // Keep the actual header on the operand stack through root retirement.
        let _ = object;
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}

fn literal_shape_flags(names: &[&str]) -> (bool, bool) {
    (
        names.iter().all(|name| {
            !crate::intrinsics::property_layouts::is_array_index(
                &scriptw_ir::decode_js_string_utf16(name),
            )
        }),
        !names.contains(&"toJSON"),
    )
}

#[cfg(test)]
mod tests {
    use super::literal_shape_flags;

    #[test]
    fn only_a_shape_miss_builds_the_relocatable_descriptor_in_p() {
        use super::{CompactDataShape, GcNullability, OrdinaryPropertyIndex};
        use crate::gc_types::{GlobalLedger, RuntimeModuleTypes};
        use crate::runtime_helpers::{HelperOwner, RuntimeHelperId};
        use scriptw_front::{parse, ParseOptions};
        use wasmparser::{Operator, Parser, Payload};

        assert_eq!(
            RuntimeHelperId::CompactDataShapeResolve.owner(),
            HelperOwner::Runtime
        );
        let source = parse(
            "function make(v) { var o = {length:v, 'unique-P-key':v}; return o; } make(1);",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&source)).unwrap();
        let types = RuntimeModuleTypes::register(crate::tests::standalone_kind()).finalize_globals(
            GlobalLedger::new(),
            false,
            0,
        );
        let schema = types.globals().schema();
        let index = |ty: wasm_encoder::RefType| match ty.heap_type {
            wasm_encoder::HeapType::Concrete(index) => index,
            _ => panic!("expected a registered GC heap type"),
        };
        let shape = index(schema.reference_type::<CompactDataShape>(GcNullability::NonNullable));
        let words =
            index(schema.reference_type::<OrdinaryPropertyIndex>(GcNullability::NonNullable));
        let relocations = Parser::new(0)
            .parse_all(&artifact.bytes)
            .find_map(|payload| match payload.unwrap() {
                Payload::CustomSection(section)
                    if section.name() == crate::program_literal_operands::SECTION_NAME =>
                {
                    Some(crate::program_literal_operands::read(section.data()).unwrap())
                }
                _ => None,
            })
            .expect("P published its literal relocation ledger");
        let mut functions = artifact.function_sizes.iter().enumerate();
        let mut descriptors = 0;
        for payload in Parser::new(0).parse_all(&artifact.bytes) {
            let Payload::CodeSectionEntry(body) = payload.unwrap() else {
                continue;
            };
            let (body_index, function) = functions.next().unwrap();
            let source_body = function.name.starts_with("js::make#");
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for (position, op) in ops.iter().enumerate() {
                assert!(
                    !matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == shape),
                    "P constructed the shape outside the R helper"
                );
                if source_body
                    && matches!(op, Operator::ArrayNewFixed { array_type_index, array_size: 2 } if *array_type_index == words)
                {
                    assert!(
                        matches!(&ops[..position], [.., Operator::GlobalGet { .. }, Operator::BrOnNonNull { relative_depth: 0 },
                        Operator::I32Const { value: runtime }, Operator::I32Const { value: program }]
                        if *runtime < 0 && *program >= 0),
                        "a shape hit must jump past both literal operands and the miss call"
                    );
                    assert!(
                        relocations
                            .iter()
                            .any(|site| site.body as usize == body_index
                                && site.operator as usize == position - 1
                                && site.kind == crate::program_literal_operands::Kind::Index),
                        "the native template can relocate the program key"
                    );
                    descriptors += 1;
                }
            }
        }
        assert!(descriptors > 0, "source literal used the shape helper");
    }

    #[test]
    fn shape_miss_flags_preserve_own_key_order_and_json_lookup() {
        assert_eq!(literal_shape_flags(&[]), (true, true));
        assert_eq!(
            literal_shape_flags(&["4294967294", "toJSON"]),
            (false, false)
        );
        assert_eq!(
            literal_shape_flags(&["4294967295", "00", "toJson"]),
            (true, true)
        );
        assert_eq!(literal_shape_flags(&["toJSON"]), (true, false));
        assert_eq!(literal_shape_flags(&["0"]), (false, true));
    }
}
