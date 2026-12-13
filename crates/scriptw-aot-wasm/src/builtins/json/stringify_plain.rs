//! SerializeJSONProperty for calls with no replacer function, no property
//! list and an empty gap. Values arrive after their member Get.
//!
//! Packed Arrays and ordered compact ordinary objects can share a live
//! cursor and a bounded active path when their own storage and Realm
//! protectors prove that "toJSON" is absent. The continuation preserves the
//! original Array length or object keys and the current member across a Get
//! or general serialization. A separate call-free prototype walk admits
//! other Array and ordinary object layouts.
//!
//! A value declined before traversal goes whole to the general helper by
//! tail call. Once traversal begins, only the current member can enter the
//! general helper. Member order, abrupt completions and the ancestor cycle
//! check use the same rules throughout.
use super::*;
use crate::objects::{ChainAnswer, ChainKey};
use crate::runtime_helpers::{JsonStringifyPlainValueArguments, JsonStringifyPlainValueParameters};

mod compact_root;
pub(crate) use compact_root::JsonIntegerPass;
mod key_cache;
mod key_output;
mod traversal;

impl FunctionBuilder<'_> {
    /// Whether this JSON.stringify call is in a plain context: the replacer
    /// is no function (`callable` is false), there is no property list and
    /// the gap is empty.
    pub(super) fn emit_json_plain_context_i32(
        &self,
        callable: I32Local,
        property_list: &GcLocal<ValueArray, Nullable>,
        gap: &GcLocal<StringValue>,
        f: &mut Function,
    ) -> I32Local {
        let s = self.runtime_schema();
        let plain = s.reserve_i32_local(f);
        let gap_length = s.reserve_i64_local(f);
        self.emit_native_gc_string_length(gap, gap_length, f);
        callable.load(f);
        f.instruction(&Instruction::I32Eqz);
        property_list.load(s, f).is_null(f);
        f.instruction(&Instruction::I32And);
        gap_length.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32And);
        plain.store(f);
        s.release_i64_local(gap_length, f);
        plain
    }

    /// Calls the hot entry for `value`, already fetched from its holder
    /// under `key`, and leaves the appended flag in `out`: Undefined when
    /// nothing was appended. Only a plain context may call it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_stringify_plain_call(
        &mut self,
        value: &ValueLocals,
        key: &ValueLocals,
        member: impl Into<GcIndex>,
        context: &GcLocal<JsonStringifyContext>,
        indent: I64Local,
        out: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let result = s.reserve_completion(f);
        // Nested containers recurse through the hot entry as deeply as the
        // value nests: a guarded recursive edge, like the general helper's.
        s.emit_native_recursion_exhausted_i32(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_runtime_error(
            NativeErrorKind::RangeError,
            RuntimeErrorMessage::MAXIMUM_NATIVE_RECURSION_DEPTH_EXCEEDED,
            &result,
            f,
        )?;
        f.instruction(&Instruction::Else);
        let base = self.runtime_helper_base()?;
        let arguments = JsonStringifyPlainValueArguments::new(
            value,
            key,
            member,
            context,
            indent,
            self.current_program(),
        );
        s.emit_native_recursion_counted(f, |f| {
            s.call_helper(arguments, base, f).store(&result, f);
            Ok::<(), EmitError>(())
        })?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Only the abrupt edge writes this function's completion.
        self.emit_propagate_pending_throw(&result, &[], f);
        out.copy_from(result.value(), f);
        result.clear(f);
        Ok(())
    }

    pub(crate) fn compile_json_stringify_plain_value_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::JsonStringifyPlainValue);
        let prev_outline = self.outline_packed_eq_unpack;
        self.outline_packed_eq_unpack = false;
        let parameters = self.helper_parameters::<JsonStringifyPlainValueParameters>(&mut f);
        self.completion().initialize(&mut f);
        let s = self.runtime_schema();
        let overflow = self.open_frame(ControlFrameKind::Block, &mut f);
        self.rarely_taken(overflow, &mut f);
        let overflow_label = self.local_branch_label(overflow);
        let general = self.open_frame(ControlFrameKind::Block, &mut f);
        self.rarely_taken(general, &mut f);
        let serialized = self.open_frame(ControlFrameKind::Block, &mut f);
        let fallback = self.open_frame(ControlFrameKind::Block, &mut f);
        self.rarely_taken(fallback, &mut f);
        self.emit_json_plain_traversal_or_branch(
            &parameters.value,
            &parameters.key,
            parameters.member,
            &parameters.context,
            parameters.indent,
            fallback,
            overflow_label,
            &mut f,
        )?;
        self.emit_branch_to_target(serialized, &mut f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_plain_container_or_branch(
            &parameters.value,
            &parameters.key,
            parameters.member,
            &parameters.context,
            parameters.indent,
            general,
            overflow_label,
            &mut f,
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let appended = s.reserve_value_local(&mut f);
        appended.set_scalar(ScalarValue::Boolean(true), &mut f);
        self.completion().set_normal(&appended, &mut f);
        appended.clear(&mut f);
        self.completion().emit(&mut f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Nothing has been observed yet: the general helper performs the
        // whole SerializeJSONProperty of the fetched value in this frame.
        s.return_call_helper(
            JsonStringifyValueArguments::new(
                &parameters.value,
                &parameters.key,
                GcIndex::Constant(1),
                parameters.member,
                &parameters.context,
                parameters.indent,
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            &mut f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let realm = s.reserve_gc_local(&mut f).initialize(
            s.field(JsonStringifyContextSchema::REALM)
                .read(&parameters.context, s, &mut f)
                .reference(),
            &mut f,
        );
        self.emit_json_string_length_overflow_error(&realm, &mut f)?;
        realm.clear(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        self.outline_packed_eq_unpack = prev_outline;
        Ok(self.finish_function(f))
    }

    /// Serializes an actual Array or ordinary object whose chain provably
    /// lacks "toJSON", and branches to `general`, having observed nothing,
    /// for every other value.
    #[allow(clippy::too_many_arguments)]
    fn emit_json_plain_container_or_branch(
        &mut self,
        value: &ValueLocals,
        key: &ValueLocals,
        member: I32Local,
        context: &GcLocal<JsonStringifyContext>,
        indent: I64Local,
        general: ControlTarget,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let is_array = s.reserve_i32_local(f);
        let selected_header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let selected = self.open_frame(ControlFrameKind::Block, f);
        let ordinary = self.open_frame(ControlFrameKind::Block, f);
        let array = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(ordinary),
                f,
            ),
            f,
        );
        selected_header.replace(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference()
                .nullable(),
            f,
        );
        array.clear(f);
        is_array.set_constant(1, f);
        self.emit_branch_to_target(selected, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        selected_header.replace(
            value
                .sealed_reference_or_branch::<OrdinaryObject>(
                    s,
                    self.local_branch_label(general),
                    f,
                )
                .nullable(),
            f,
        );
        is_array.set_constant(0, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let header = s
            .reserve_gc_local(f)
            .initialize(selected_header.load(s, f).require_non_null(f), f);
        selected_header.clear(f);
        let captured_compact = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        self.emit_json_plain_to_json_absent_or_branch(&header, &captured_compact, general, f)?;
        // SerializeJSONProperty steps 2 to 4 had no effect; step 10 serializes
        // `value`, whose IsArray is exactly `is_array`.
        self.emit_json_cycle_enter(value, context, indent, f)?;
        let accumulator = s.reserve_gc_local(f).initialize(
            s.field(JsonStringifyContextSchema::OUTPUT)
                .read(context, s, f)
                .reference(),
            f,
        );
        self.emit_json_append_plain_member_prefix(key, member, &accumulator, overflow, f);
        accumulator.clear(f);
        is_array.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(value.cast_reference::<ArrayObject>(s, f), f);
        self.emit_json_plain_array_elements(value, &array, context, indent, overflow, f)?;
        array.clear(f);
        f.instruction(&Instruction::Else);
        self.emit_json_plain_object_members(
            value,
            &header,
            &captured_compact,
            context,
            indent,
            overflow,
            f,
        )?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        captured_compact.clear(f);
        header.clear(f);
        s.release_i32_local(is_array, f);
        Ok(())
    }

    /// Falls through when the object whose header is `header` and every
    /// object on its prototype chain lack "toJSON", which is then exactly
    /// the undefined result of Get(value, "toJSON"); branches to `decline`,
    /// having observed nothing, for every chain the call-free walk cannot
    /// prove that of. "toJSON" is neither an array index nor "length", so an
    /// Array's header (and an Array prototype's) answers for it.
    ///
    /// When the fast compact path proves absence, `captured_compact` is
    /// populated if the shape also satisfies plain-object enumeration
    /// (`OWN_KEYS_ORDERED` and default data attributes), avoiding a second
    /// shape check in `emit_json_plain_object_members`.
    fn emit_json_plain_to_json_absent_or_branch(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        captured_compact: &GcLocal<CompactDataShape, Nullable>,
        decline: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let default_attributes = crate::heap::StoredPropertyAttributes::Data {
            writable: true,
            enumerable: true,
            configurable: true,
        }
        .descriptor_word()
        .as_i32();
        let proved = self.open_frame(ControlFrameKind::Block, f);
        let slow = self.open_frame(ControlFrameKind::Block, f);
        let prototype = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        self.emit_prototype_chain_lacks_to_json_or_branch(&prototype, slow, f);
        prototype.clear(f);
        // Prototype chain provably lacks "toJSON". Check only the object's own
        // header: compact shapes carry an immutable LACKS_TO_JSON witness, and
        // empty dictionaries (nearly all Arrays) return absent in 2 loads
        // without interning or hashing "toJSON".
        let fast_absent = s.reserve_i32_local(f);
        fast_absent.set_constant(0, f);
        let fast_done = self.open_frame(ControlFrameKind::Block, f);
        let try_out_of_line = self.open_frame(ControlFrameKind::Block, f);
        let shape = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(header, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(try_out_of_line), f),
            f,
        );
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&shape, s, f)
            .store(fast_absent, f);
        s.field(CompactDataShapeSchema::OWN_KEYS_ORDERED)
            .read(&shape, s, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Const(default_attributes));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        captured_compact.replace(shape.load(s, f).nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        shape.clear(f);
        self.emit_branch_to_target(fast_done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let storage = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        let try_empty_dict = self.open_frame(ControlFrameKind::Block, f);
        let array_compact = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(try_empty_dict),
                f,
            ),
            f,
        );
        let shape = s.reserve_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array_compact, s, f)
                .reference(),
            f,
        );
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&shape, s, f)
            .store(fast_absent, f);
        s.field(CompactDataShapeSchema::OWN_KEYS_ORDERED)
            .read(&shape, s, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Const(default_attributes));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        captured_compact.replace(shape.load(s, f).nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        array_compact.clear(f);
        shape.clear(f);
        self.emit_branch_to_target(fast_done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let dict = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                s,
                self.local_branch_label(fast_done),
                f,
            ),
            f,
        );
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dict, s, f);
        dict.clear(f);
        f.instruction(&Instruction::I32Eqz);
        fast_absent.store(f);
        storage.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        fast_absent.load(f);
        s.release_i32_local(fast_absent, f);
        self.emit_branch_if_to_target(proved, f);
        let name = self.emit_json_string("toJSON", f)?;
        let key = crate::operations::PropertyKeyLocals::from_string(s, &name, f);
        let absent = self.emit_ordinary_header_own_property_absent_i32(header, &key, f)?;
        key.clear(f);
        name.clear(f);
        absent.load(f);
        s.release_i32_local(absent, f);
        self.emit_branch_if_to_target(proved, f);
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let name = self.emit_json_string("toJSON", f)?;
        let hash = s.reserve_i64_local(f);
        self.emit_string_key_hash(&name, hash, f);
        let named = s.reserve_i32_local(f);
        named.set_constant(1, f);
        let scratch = s.reserve_value_local(f);
        self.emit_chain_walk(
            header,
            ChainKey::String { name: &name, hash },
            named,
            ChainAnswer::Absence,
            &scratch,
            decline,
            f,
        );
        scratch.clear(f);
        s.release_i32_local(named, f);
        s.release_i64_local(hash, f);
        name.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// SerializeJSONArray of an actual Array in a plain context, after its
    /// cycle check: every element is Get(value, index) for an index below
    /// the length read once here, and an element that serializes to
    /// undefined is spelled null.
    fn emit_json_plain_array_elements(
        &mut self,
        value: &ValueLocals,
        array: &GcLocal<ArrayObject>,
        context: &GcLocal<JsonStringifyContext>,
        indent: I64Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let accumulator = s.reserve_gc_local(f).initialize(
            s.struct_type::<JsonStringifyContext>()
                .field(JsonStringifyContextSchema::OUTPUT)
                .read(context, s, f)
                .reference(),
            f,
        );
        self.emit_json_append_literal(&accumulator, "[", overflow, f);
        let length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(array, s, f)
            .store_i64(length, f);
        let child_depth = s.reserve_i64_local(f);
        indent.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        child_depth.store(f);
        let index = s.reserve_i64_local(f);
        let found = s.reserve_i32_local(f);
        let appended = s.reserve_i32_local(f);
        let key_value = s.reserve_value_local(f);
        let entry = s.reserve_value_local(f);
        let result = s.reserve_value_local(f);
        json_i64(index, 0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(done, f);
        index.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_append_literal(&accumulator, ",", overflow, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        index.load(f);
        f.instruction(&Instruction::F64ConvertI64U);
        f.instruction(&Instruction::I64ReinterpretF64);
        key_value.scalar().store(f);
        key_value.set_number(key_value.scalar(), f);
        let serialized = self.open_frame(ControlFrameKind::Block, f);
        // Get(value, index): an own data element directly, and otherwise
        // (a hole, an accessor, an index past a shrunk storage) Get.
        self.emit_array_own_indexed_value(array, index, &entry, found, f);
        found.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let text = s
            .reserve_gc_local(f)
            .initialize(self.emit_json_index_string(key_value.scalar(), f)?, f);
        self.emit_json_get(value, &text, &entry, f)?;
        text.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        json_i32(appended, 1, f);
        result.set_boolean(appended, f);
        self.emit_json_serialize_primitive(&entry, &accumulator, serialized, overflow, f)?;
        result.set_undefined(f);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Undefined, f);
        self.emit_branch_if_to_target(serialized, f);
        self.emit_json_stringify_plain_call(
            &entry,
            &key_value,
            GcIndex::Constant(0),
            context,
            child_depth,
            &result,
            f,
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_tag_test(&result, WasmRuntimeValueTag::Undefined, f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_append_literal(&accumulator, "null", overflow, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        json_increment(index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_append_literal(&accumulator, "]", overflow, f);
        result.clear(f);
        entry.clear(f);
        key_value.clear(f);
        s.release_i32_local(appended, f);
        s.release_i32_local(found, f);
        s.release_i64_local(index, f);
        s.release_i64_local(child_depth, f);
        s.release_i64_local(length, f);
        accumulator.clear(f);
        Ok(())
    }

    /// Compact roots with primitive fields or short packed primitive arrays
    /// can finish without a context or active path.
    /// Every member read here is from proved compact data storage, so an
    /// opaque member can discard the speculative output and enter the
    /// shared traversal before the root has made any observable reads.
    pub(super) fn emit_json_compact_root_or_branch(
        &mut self,
        value: &ValueLocals,
        result: &ValueLocals,
        general: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        const COMPACT_ROOT_MAX_MEMBERS: i32 = 6;
        let s = self.runtime_schema();
        let header = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(general),
                f,
            ),
            f,
        );
        // A declined root has produced no output. Leave other prototypes and
        // layouts to the general plain path, which already walks their chains.
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        self.emit_unchanged_object_prototype_or_branch(&prototype, general, f);
        prototype.clear(f);
        let (shape, array_values) = self.emit_json_ordered_compact_storage(&header, general, f);
        let cache = self.emit_json_key_cache_or_branch(&shape, general, f);
        shape.clear(f);
        let prefix = s.reserve_i64_local(f);
        s.array_type::<CompactScalarArray>()
            .read(&cache, GcIndex::Constant(0), s, f)
            .store_i64(prefix, f);
        let count = s.reserve_i32_local(f);
        prefix.load(f);
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        count.store(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(COMPACT_ROOT_MAX_MEMBERS));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(general, f);

        let done = self.open_frame(ControlFrameKind::Block, f);
        let growable = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_exact_compact_root(
            &header,
            &array_values,
            &cache,
            count,
            prefix,
            result,
            growable,
            general,
            f,
        );
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let accumulator = s
            .reserve_gc_local(f)
            .initialize(StringAccumulatorCursor::allocate(s, 32, f), f);

        // Growth updates the backing, but only close publishes the cursor length.
        // On any decline (including speculative overflow) the general path starts
        // at the original empty prefix and observes getters and errors in order.
        let overflow_label = self.local_branch_label(general);
        let output = StringAccumulatorCursor::open(&accumulator, self.runtime_helper_base, s, f);
        output.push_literal(&accumulator, "{", overflow_label, s, f);
        let member = s.reserve_value_local(f);
        let index = s.reserve_i32_local(f);
        let emitted = s.reserve_i32_local(f);
        index.set_constant(0, f);
        emitted.set_constant(0, f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(finished, f);
        // The snapshot is current throughout this path: even Number and
        // String serialization only use their primitive payloads.
        self.emit_json_compact_value_at(&header, &array_values, index, &member, f);
        let omit = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_tag_test(&member, WasmRuntimeValueTag::Undefined, f);
        self.emit_json_tag_test(&member, WasmRuntimeValueTag::Symbol, f);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(omit, f);

        let primitive = s.reserve_i32_local(f);
        self.emit_json_serializable_primitive_i32(&member, f);
        primitive.store(f);
        primitive.load(f);
        self.emit_json_tag_test(&member, WasmRuntimeValueTag::Array, f);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        emitted.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.push_literal(&accumulator, ",", overflow_label, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let fragment = key_cache::JsonKeyFragment::read(&cache, index, s, f);
        let reservation = s.reserve_i32_local(f);
        fragment.length().load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        reservation.store(f);
        output.reserve(&accumulator, reservation, overflow_label, s, f);
        key_output::KeyOutput::Growable(&output).write(self, &cache, &fragment, output.length(), f);
        s.release_i32_local(reservation, f);
        fragment.clear(s, f);
        primitive.load(f);
        s.release_i32_local(primitive, f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_serialize_primitive_into_cursor(
            &member,
            &accumulator,
            &output,
            overflow_label,
            f,
        )?;
        f.instruction(&Instruction::Else);
        self.emit_json_root_leaf_array_or_branch(&member, &accumulator, &output, general, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        emitted.set_constant(1, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Self::emit_json_advance_member(index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        output.push_literal(&accumulator, "}", overflow_label, s, f);
        output.close(&accumulator, s, f);
        member.clear(f);
        s.release_i32_local(index, f);
        s.release_i32_local(emitted, f);
        let text = s
            .reserve_gc_local(f)
            .initialize(StringAccumulatorCursor::publish(&accumulator, s, f), f);
        result.set_reference(&text, s, f);
        text.clear(f);
        accumulator.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        cache.clear(f);
        s.release_i64_local(prefix, f);
        array_values.clear(f);
        header.clear(f);
        s.release_i32_local(count, f);
        Ok(())
    }

    /// A function is omitted only once its whole "toJSON" lookup is proved
    /// absent. Proxies and unsupported chains leave before any JS can run.
    fn emit_json_callable_without_to_json_or_branch(
        &mut self,
        value: &ValueLocals,
        decline: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        self.emit_json_tag_test(value, WasmRuntimeValueTag::Function, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let chosen = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let selected = self.open_frame(ControlFrameKind::Block, f);
        let bound = self.open_frame(ControlFrameKind::Block, f);
        let function = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<FunctionObject>(
                s,
                self.local_branch_label(bound),
                f,
            ),
            f,
        );
        chosen.replace(
            s.field(FunctionObjectSchema::OBJECT)
                .read(&function, s, f)
                .reference()
                .nullable(),
            f,
        );
        function.clear(f);
        self.emit_branch_to_target(selected, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let function = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<BoundFunction>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        chosen.replace(
            s.field(BoundFunctionSchema::OBJECT)
                .read(&function, s, f)
                .reference()
                .nullable(),
            f,
        );
        function.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let header = s
            .reserve_gc_local(f)
            .initialize(chosen.load(s, f).require_non_null(f), f);
        chosen.clear(f);
        let name = self.emit_json_string("toJSON", f)?;
        let key = PropertyKeyLocals::from_string(s, &name, f);
        let budget = s.reserve_i32_local(f);
        budget.set_constant(1, f);
        let proved = self.open_frame(ControlFrameKind::Block, f);
        let hop = self.open_frame(ControlFrameKind::Loop, f);
        self.emit_json_callable_header_lacks_to_json_or_branch(&header, &key, decline, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        prototype.load(s, f).is_null(f);
        self.emit_branch_if_to_target(proved, f);
        let extended = self.open_frame(ControlFrameKind::Block, f);
        self.emit_unchanged_object_prototype_or_branch(&prototype, extended, f);
        self.emit_branch_to_target(proved, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // The function's immediate prototype is commonly %Function.prototype%.
        // A longer or exotic chain is left to the full lookup.
        budget.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        budget.set_constant(0, f);
        let function_prototype = s.reserve_gc_local(f).initialize(
            prototype.sealed_subtype_or_branch::<FunctionObject>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        header.replace(
            s.field(FunctionObjectSchema::OBJECT)
                .read(&function_prototype, s, f)
                .reference(),
            f,
        );
        function_prototype.clear(f);
        prototype.clear(f);
        self.emit_branch_to_target(hop, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(budget, f);
        key.clear(f);
        name.clear(f);
        header.clear(f);
        Ok(())
    }

    fn emit_json_callable_header_lacks_to_json_or_branch(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let proved = self.open_frame(ControlFrameKind::Block, f);
        let out_of_line = self.open_frame(ControlFrameKind::Block, f);
        let inline_shape = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(header, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(out_of_line), f),
            f,
        );
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&inline_shape, s, f);
        inline_shape.clear(f);
        self.emit_branch_if_to_target(proved, f);
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let storage = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        let other = self.open_frame(ControlFrameKind::Block, f);
        let array_compact = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        let shape = s.reserve_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array_compact, s, f)
                .reference(),
            f,
        );
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&shape, s, f);
        shape.clear(f);
        array_compact.clear(f);
        self.emit_branch_if_to_target(proved, f);
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let dictionary = self.open_frame(ControlFrameKind::Block, f);
        let layout = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(
                s,
                self.local_branch_label(dictionary),
                f,
            ),
            f,
        );
        let absent = self.emit_intrinsic_layout_lacks_key_i32(&layout, key, f);
        absent.load(f);
        s.release_i32_local(absent, f);
        layout.clear(f);
        self.emit_branch_if_to_target(proved, f);
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let dictionary = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        dictionary.clear(f);
        storage.clear(f);
        self.emit_branch_if_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    /// Snapshot the keys before reading any member. A live run keeps a
    /// single cursor across adjacent scalar members and omits values before
    /// writing their keys. Only a recursive serializer can append to this
    /// accumulator during the walk, so its call is the cursor boundary.
    fn emit_json_plain_object_members(
        &mut self,
        value: &ValueLocals,
        header: &GcLocal<OrdinaryObject>,
        captured: &GcLocal<CompactDataShape, Nullable>,
        context: &GcLocal<JsonStringifyContext>,
        indent: I64Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let accumulator = s.reserve_gc_local(f).initialize(
            s.field(JsonStringifyContextSchema::OUTPUT)
                .read(context, s, f)
                .reference(),
            f,
        );
        self.emit_json_append_literal(&accumulator, "{", overflow, f);
        let count = s.reserve_i32_local(f);
        let keys = s
            .reserve_gc_local::<PropertyKeyTable, Nullable>(f)
            .initialize_null(s, f);
        let plain_keys = s
            .reserve_gc_local::<CompactShapeKeys, Nullable>(f)
            .initialize_null(s, f);
        let plain = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize(captured.load(s, f), f);
        // A slow toJSON proof might leave an ordinary object without
        // its compact enumeration proof.
        plain.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let probed = self.emit_json_plain_data_object_shape(value, f);
        plain.replace(probed.load(s, f), f);
        probed.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        plain.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let snapshot = self.emit_json_enumerable_key_table(value, count, f)?;
        keys.replace(snapshot.load(s, f).nullable(), f);
        snapshot.clear(f);
        f.instruction(&Instruction::Else);
        let shape = s
            .reserve_gc_local(f)
            .initialize(plain.load(s, f).require_non_null(f), f);
        let shape_keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&shape, s, f)
                .reference(),
            f,
        );
        s.array_type::<CompactShapeKeys>().length(&shape_keys, s, f);
        count.store(f);
        plain_keys.replace(shape_keys.load(s, f).nullable(), f);
        shape_keys.clear(f);
        shape.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let child_depth = s.reserve_i64_local(f);
        indent.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        child_depth.store(f);
        let item = s.reserve_i32_local(f);
        let emitted = s.reserve_i32_local(f);
        let member_flag = s.reserve_i32_local(f);
        let key_value = s.reserve_value_local(f);
        let entry = s.reserve_value_local(f);
        let result = s.reserve_value_local(f);
        item.set_constant(0, f);
        emitted.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let resume = self.open_frame(ControlFrameKind::Loop, f);
        let output = StringAccumulatorCursor::open(&accumulator, self.runtime_helper_base, s, f);
        let interrupted = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        item.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(interrupted, f);
        plain_keys.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let shape_keys = s
            .reserve_gc_local(f)
            .initialize(plain_keys.load(s, f).require_non_null(f), f);
        let name = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&shape_keys, item, s, f)
                .reference(),
            f,
        );
        key_value.set_reference(&name, s, f);
        name.clear(f);
        shape_keys.clear(f);
        f.instruction(&Instruction::Else);
        let table = s
            .reserve_gc_local(f)
            .initialize(keys.load(s, f).require_non_null(f), f);
        let stored = s.reserve_gc_local(f).initialize(
            s.array_type::<PropertyKeyTable>()
                .read(&table, item, s, f)
                .reference(),
            f,
        );
        s.struct_type::<StoredValue>()
            .read_into(&stored, &key_value, s, f);
        stored.clear(f);
        table.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let got = self.open_frame(ControlFrameKind::Block, f);
        let changed = self.open_frame(ControlFrameKind::Block, f);
        plain.load(s, f).is_null(f);
        self.emit_branch_if_to_target(changed, f);
        let shape = s
            .reserve_gc_local(f)
            .initialize(plain.load(s, f).require_non_null(f), f);
        self.emit_json_plain_data_header_value_or_branch(header, &shape, item, &entry, changed, f);
        shape.clear(f);
        self.emit_branch_to_target(got, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_property_get(value, &key_value, &entry, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let advance = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_serializable_primitive_i32(&entry, f);
        self.open_frame(ControlFrameKind::If, f);
        let name = s
            .reserve_gc_local(f)
            .initialize(key_value.cast_reference::<StringValue>(s, f), f);
        self.emit_json_quote_into_cursor(&accumulator, &output, &name, Some(emitted), overflow, f);
        name.clear(f);
        self.emit_json_serialize_primitive_into_cursor(&entry, &accumulator, &output, overflow, f)?;
        emitted.set_constant(1, f);
        self.emit_branch_to_target(advance, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Undefined, f);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Symbol, f);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(advance, f);
        self.emit_json_callable_without_to_json_or_branch(&entry, interrupted, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Self::emit_json_advance_member(item, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.close(&accumulator, s, f);
        item.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);

        emitted.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        member_flag.store(f);
        self.emit_json_stringify_plain_call(
            &entry,
            &key_value,
            member_flag,
            context,
            child_depth,
            &result,
            f,
        )?;
        self.emit_json_tag_test(&result, WasmRuntimeValueTag::Undefined, f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        emitted.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Self::emit_json_advance_member(item, f);
        self.emit_branch_to_target(resume, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_append_literal(&accumulator, "}", overflow, f);
        result.clear(f);
        entry.clear(f);
        key_value.clear(f);
        s.release_i32_local(member_flag, f);
        s.release_i32_local(emitted, f);
        s.release_i32_local(item, f);
        s.release_i64_local(child_depth, f);
        plain.clear(f);
        plain_keys.clear(f);
        keys.clear(f);
        s.release_i32_local(count, f);
        accumulator.clear(f);
        Ok(())
    }

    fn emit_json_advance_member(item: I32Local, f: &mut Function) {
        item.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        item.store(f);
    }
}
