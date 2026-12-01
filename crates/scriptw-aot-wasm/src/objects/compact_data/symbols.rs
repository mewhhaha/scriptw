//! One or two default Symbol data properties owned by a fresh ordinary header.
//! Entry-based consumers promote the storage in insertion order.
use super::*;

impl FunctionBuilder<'_> {
    pub(super) fn emit_first_inline_symbol(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &GcLocal<SymbolValue>,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        self.emit_inline_symbol_identity(key, f);
        let storage = s.reserve_gc_local(f).initialize(
            s.struct_type::<InlineSymbolPropertyStorage>().construct(
                (
                    GcOperand::reference(key, s),
                    GcOperand::null(s),
                    GcOperand::i64_local(value.scalar()),
                    GcOperand::i64(0),
                    GcOperand::eq_reference(value.reference()),
                    GcOperand::null_eq(),
                    GcOperand::i32_local(value.tag()),
                    GcOperand::i32(0),
                ),
                f,
            ),
            f,
        );
        s.field(OrdinaryObjectSchema::PROPERTIES).write(
            object,
            GcOperand::subtype_reference(&storage, s),
            s,
            f,
        );
        storage.clear(f);
    }

    pub(super) fn emit_second_inline_symbol_or_branch(
        &mut self,
        storage: &GcLocal<InlineSymbolPropertyStorage>,
        key: &GcLocal<SymbolValue>,
        value: &ValueLocals,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.field(InlineSymbolPropertyStorageSchema::KEY1)
            .read(storage, s, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        s.field(InlineSymbolPropertyStorageSchema::KEY0)
            .read(storage, s, f)
            .reference();
        key.load(s, f);
        f.instruction(&Instruction::RefEq);
        self.emit_branch_if_to_target(fallback, f);
        self.emit_inline_symbol_identity(key, f);
        s.field(InlineSymbolPropertyStorageSchema::SCALAR1).write(
            storage,
            GcOperand::i64_local(value.scalar()),
            s,
            f,
        );
        s.field(InlineSymbolPropertyStorageSchema::REFERENCE1)
            .write(storage, GcOperand::eq_reference(value.reference()), s, f);
        s.field(InlineSymbolPropertyStorageSchema::TAG1).write(
            storage,
            GcOperand::i32_local(value.tag()),
            s,
            f,
        );
        s.field(InlineSymbolPropertyStorageSchema::KEY1).write(
            storage,
            GcOperand::nullable_reference(key, s),
            s,
            f,
        );
    }

    fn emit_inline_symbol_identity(&mut self, symbol: &GcLocal<SymbolValue>, f: &mut Function) {
        // Instanceof guards use an unhashed @@hasInstance as an Agent-wide
        // absence witness. Publication preserves that witness in either layout.
        let s = self.runtime_schema();
        let hash = s.reserve_i64_local(f);
        self.emit_symbol_key_hash(symbol, hash, f);
        s.release_i64_local(hash, f);
    }

    /// Branches to `found` on an exact Symbol match, filling `value`.
    pub(in crate::objects) fn emit_inline_symbol_probe(
        &mut self,
        storage: &GcLocal<InlineSymbolPropertyStorage>,
        key: &ValueLocals,
        value: &ValueLocals,
        found: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let absent = self.open_frame(ControlFrameKind::Block, f);
        key.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(absent, f);
        macro_rules! slot {
            ($first:expr, $key:ident) => {{
                s.field(InlineSymbolPropertyStorageSchema::$key)
                    .read(storage, s, f)
                    .reference();
                key.reference().load(f);
                f.instruction(&Instruction::RefEq);
                self.open_frame(ControlFrameKind::If, f);
                self.emit_read_inline_symbol_value(storage, $first, value, f);
                self.emit_branch_to_target(found, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }};
        }
        slot!(true, KEY0);
        slot!(false, KEY1);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_read_inline_symbol_value(
        &self,
        storage: &GcLocal<InlineSymbolPropertyStorage>,
        first: bool,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        macro_rules! fields {
            ($tag:ident, $scalar:ident, $reference:ident) => {{
                s.field(InlineSymbolPropertyStorageSchema::$tag)
                    .read(storage, s, f)
                    .store(value.tag(), f);
                s.field(InlineSymbolPropertyStorageSchema::$scalar)
                    .read(storage, s, f)
                    .store_i64(value.scalar(), f);
                s.field(InlineSymbolPropertyStorageSchema::$reference)
                    .read(storage, s, f)
                    .store_eq(value.reference(), f);
            }};
        }
        if first {
            fields!(TAG0, SCALAR0, REFERENCE0);
        } else {
            fields!(TAG1, SCALAR1, REFERENCE1);
        }
    }

    pub(super) fn emit_promote_inline_symbols(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        storage: &GcLocal<InlineSymbolPropertyStorage>,
        f: &mut Function,
    ) -> GcLocal<OrdinaryPropertyStorage> {
        let s = self.runtime_schema();
        let entries = s
            .reserve_gc_local(f)
            .initialize(s.empty_property_table(f), f);
        let buckets = s
            .reserve_gc_local(f)
            .initialize(s.empty_property_index(f), f);
        let dictionary = s.reserve_gc_local(f).initialize(
            s.struct_type::<OrdinaryPropertyStorage>().construct(
                (
                    GcOperand::reference(&entries, s),
                    GcOperand::i32(0),
                    GcOperand::reference(&buckets, s),
                ),
                f,
            ),
            f,
        );
        buckets.clear(f);
        entries.clear(f);
        let first = s.reserve_gc_local(f).initialize(
            s.field(InlineSymbolPropertyStorageSchema::KEY0)
                .read(storage, s, f)
                .reference(),
            f,
        );
        self.emit_promote_inline_symbol(&dictionary, storage, &first, true, f);
        first.clear(f);
        let second = s.reserve_gc_local(f).initialize(
            s.field(InlineSymbolPropertyStorageSchema::KEY1)
                .read(storage, s, f)
                .reference(),
            f,
        );
        second.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let key = s
            .reserve_gc_local(f)
            .initialize(second.load(s, f).require_non_null(f), f);
        self.emit_promote_inline_symbol(&dictionary, storage, &key, false, f);
        key.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        second.clear(f);
        s.field(OrdinaryObjectSchema::PROPERTIES).write(
            object,
            GcOperand::subtype_reference(&dictionary, s),
            s,
            f,
        );
        dictionary
    }

    fn emit_promote_inline_symbol(
        &mut self,
        dictionary: &GcLocal<OrdinaryPropertyStorage>,
        storage: &GcLocal<InlineSymbolPropertyStorage>,
        symbol: &GcLocal<SymbolValue>,
        first: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let key = PropertyKeyLocals::from_symbol(s, symbol, f);
        let value = s.reserve_value_local(f);
        self.emit_read_inline_symbol_value(storage, first, &value, f);
        let descriptor = self.emit_alloc_data_property_descriptor_with_word(
            GcOperand::descriptor_word(transition::default_data_attributes()),
            &value,
            f,
        );
        let hash = s.reserve_i64_local(f);
        self.emit_property_key_hash(&key, hash, f);
        self.emit_ordinary_insert_in_dictionary(
            dictionary,
            hash,
            DictionaryInsertKey::Absent(&key),
            &descriptor,
            f,
        );
        s.release_i64_local(hash, f);
        descriptor.clear(f);
        value.clear(f);
        key.clear(f);
    }
}
