//! Single-word polymorphic `eqref` (`PackedEqValue`) packing/unpacking for GC
//! heap containers (`MapEntry`, `SetEntry`, `PackedValueTable`):
//! - `ref.null eq`: empty/hole slot (nullable containers only)
//! - `i31ref`: signed 31-bit Smi `[-2^30, 2^30 - 1]` (excluding `-0.0`)
//! - `PackedPrimitive`: 4 immutable singleton globals (`undefined`, `null`, `false`, `true`)
//! - `BoxedNumber`: 16 B immutable struct for non-Smi `f64`, `-0.0`, `NaN`, `±Infinity`
//! - All JS reference layouts (`StringValue`, `SymbolValue`, `BigIntValue`,
//!   `JavaScriptObject` subtypes): stored directly as `eqref` with zero wrapper.

use super::*;

const I31_NON_NULL: RefType = RefType {
    nullable: false,
    heap_type: HeapType::Abstract {
        shared: false,
        ty: wasm_encoder::AbstractHeapType::I31,
    },
};

/// Pushes a non-null `(ref eq)` encoding IEEE-754 `f64` `bits`:
/// signed 31-bit integer values in `[-2^30, 2^30 - 1]` (excluding `-0.0`)
/// become an unboxed `i31ref`; all other numbers allocate `BoxedNumber(bits)`.
pub(crate) fn emit_pack_number_bits_to_stack(
    bits: I64Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let float_val = schema.reserve_f64_local(function);
    let int_val = schema.reserve_i32_local(function);

    bits.load(function);
    function.instruction(&Instruction::F64ReinterpretI64);
    float_val.store(function);
    float_val.load(function);
    function.instruction(&Instruction::I32TruncSatF64S);
    int_val.store(function);

    // Exact Smi predicate:
    //   f64.convert_i32_s(i) == f
    //   && (i.wrapping_add(0x4000_0000) >=_s 0)
    //   && (bits != i64::MIN)   // excludes -0.0
    int_val.load(function);
    function.instruction(&Instruction::F64ConvertI32S);
    float_val.load(function);
    function.instruction(&Instruction::F64Eq);

    int_val.load(function);
    function.instruction(&Instruction::I32Const(0x4000_0000));
    function.instruction(&Instruction::I32Add);
    function.instruction(&Instruction::I32Const(0));
    function.instruction(&Instruction::I32GeS);
    function.instruction(&Instruction::I32And);

    bits.load(function);
    function.instruction(&Instruction::I64Const(i64::MIN));
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::I32And);

    function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(
        RefType {
            nullable: false,
            heap_type: RefType::EQREF.heap_type,
        },
    ))));
    int_val.load(function);
    function.instruction(&Instruction::RefI31);
    function.instruction(&Instruction::Else);
    bits.load(function);
    function.instruction(&Instruction::StructNew(
        schema.struct_type::<BoxedNumber>().type_index().raw(),
    ));
    function.instruction(&Instruction::End);

    schema.release_i32_local(int_val, function);
    schema.release_f64_local(float_val, function);
}

/// Packs raw IEEE-754 `f64` `bits` into `destination` (guaranteed non-null).
pub(crate) fn pack_number_bits_to_eqref(
    bits: I64Local,
    destination: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    emit_pack_number_bits_to_stack(bits, schema, function);
    destination.store(function);
}

/// Pushes a non-null `PackedEqValue` (`eqref`) for `value` directly onto the
/// Wasm stack via inline tag dispatch (zero helper call, zero GC safepoint on
/// reference/Smi/primitive paths).
pub(crate) fn pack_value_to_eqref_stack(
    value: &ValueLocals,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let eq_ty = ValType::Ref(RefType::EQREF);
    // Tags >= String (4..=10) are all direct non-null GC reference values.
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
    function.instruction(&Instruction::I32GeS);
    function.instruction(&Instruction::If(BlockType::Result(eq_ty)));
    value.reference().load(function);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Result(eq_ty)));
    emit_pack_number_bits_to_stack(value.scalar(), schema, function);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Result(eq_ty)));
    value.scalar().load(function);
    function.instruction(&Instruction::I64Eqz);
    function.instruction(&Instruction::If(BlockType::Result(eq_ty)));
    let _ = schema.packed_false(function);
    function.instruction(&Instruction::Else);
    let _ = schema.packed_true(function);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::If(BlockType::Result(eq_ty)));
    let _ = schema.packed_undefined(function);
    function.instruction(&Instruction::Else);
    let _ = schema.packed_null(function);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
}

/// Packs a live 3-lane `ValueLocals` into a non-null `EqRefLocal`.
pub(crate) fn pack_value_to_eqref(
    value: &ValueLocals,
    destination: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    pack_value_to_eqref_stack(value, schema, function);
    destination.store(function);
}

/// Compact fast-path pack: handles all GC reference tags (`tag >= String`)
/// inline with zero call and zero safepoint, calling `helper::packed_eq_pack`
/// only for primitives (`undefined`, `null`, `boolean`, `number`).
pub(crate) fn pack_value_ref_fast_or_call(
    value: &ValueLocals,
    destination: &EqRefLocal,
    schema: &RuntimeSchema,
    helper_base: crate::runtime_helpers::RuntimeHelperFunctionBase,
    function: &mut Function,
) {
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
    function.instruction(&Instruction::I32GeS);
    function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(
        RefType::EQREF,
    ))));
    value.reference().load(function);
    function.instruction(&Instruction::Else);
    let _ = schema.call_helper(
        crate::runtime_helpers::PackedEqPackArguments::new(value),
        helper_base,
        function,
    );
    function.instruction(&Instruction::End);
    destination.store(function);
}

/// Packs an existing `StoredValue` into a non-null `EqRefLocal`.
pub(crate) fn pack_stored_value_to_eqref<N: GcFieldNullability>(
    stored: &GcLocal<StoredValue, N>,
    destination: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let temp = schema.reserve_value_local(function);
    schema
        .struct_type::<StoredValue>()
        .read_into(stored, &temp, schema, function);
    pack_value_to_eqref(&temp, destination, schema, function);
    temp.clear(function);
}

/// Unpacks a non-null `PackedEqValue` (`source`) into 3-lane `destination` via
/// a single-load stack-threaded `br_on_cast` cascade (zero host subtype query).
pub(crate) fn unpack_eqref_into_value(
    source: &EqRefLocal,
    destination: &ValueLocals,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let from = RefType::EQREF;
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let boxed_num_ty = schema.reference_type::<BoxedNumber>(GcNullability::NonNullable);
    let ordinary_ty = schema.reference_type::<OrdinaryObject>(GcNullability::NonNullable);
    let prim_ty = schema.reference_type::<PackedPrimitive>(GcNullability::NonNullable);
    let array_ty = schema.reference_type::<ArrayObject>(GcNullability::NonNullable);
    let func_ty = schema.reference_type::<FunctionObject>(GcNullability::NonNullable);
    let bound_ty = schema.reference_type::<BoundFunction>(GcNullability::NonNullable);
    let args_ty = schema.reference_type::<ArgumentsObject>(GcNullability::NonNullable);
    let symbol_ty = schema.reference_type::<SymbolValue>(GcNullability::NonNullable);
    let bigint_ty = schema.reference_type::<BigIntValue>(GcNullability::NonNullable);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();

    // Open target blocks outermost-to-innermost; close innermost-to-outermost.
    // Ordered hottest-first for JS edge/micro workloads.
    // Sealed Latin1String tests first and Utf16String tests after hot non-strings,
    // both targeting the StringValue arm without triggering Wasmtime's open-type
    // host subtype query.
    let targets = [
        string_ty,
        I31_NON_NULL,
        ordinary_ty,
        array_ty,
        func_ty,
        prim_ty,
        boxed_num_ty,
        bound_ty,
        args_ty,
        symbol_ty,
        bigint_ty,
    ];
    let mut labels = Vec::with_capacity(targets.len());
    for &ty in targets.iter().rev() {
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
        labels.push((ty, function.label_depth()));
    }
    labels.reverse();

    source.load(function);
    let string_label = labels[0].1;
    function.branch_on_cast_to_label(string_label, from, latin1_ty);
    for &(ty, label) in &labels[1..] {
        function.branch_on_cast_to_label(label, from, ty);
    }
    function.branch_on_cast_to_label(string_label, from, utf16_ty);

    // Fallback: any other JavaScriptObject subtype (Map, Set, Proxy, Date, etc.).
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Object.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 0: StringValue
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::String.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 1: i31ref -> Smi Number
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::I31GetS);
    function.instruction(&Instruction::F64ConvertI32S);
    function.instruction(&Instruction::I64ReinterpretF64);
    destination.scalar().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Number.tag(), function);
    destination.reference().clear(function);
    function.branch_to_label(done);

    // 2: OrdinaryObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Object.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 3: ArrayObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Array.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 4: FunctionObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Function.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 5: PackedPrimitive (undefined / null / false / true)
    function.instruction(&Instruction::End);
    let prim = schema
        .reserve_gc_local::<PackedPrimitive, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    schema
        .field(PackedPrimitiveSchema::TAG)
        .read(&prim, schema, function)
        .store(destination.tag(), function);
    schema
        .field(PackedPrimitiveSchema::SCALAR)
        .read(&prim, schema, function)
        .on_stack();
    function.instruction(&Instruction::I64ExtendI32U);
    destination.scalar().store(function);
    destination.reference().clear(function);
    prim.clear(function);
    function.branch_to_label(done);

    // 6: BoxedNumber
    function.instruction(&Instruction::End);
    schema
        .field(BoxedNumberSchema::BITS)
        .read_top(GcStackReference::<BoxedNumber>::new(), function)
        .store_i64(destination.scalar(), function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Number.tag(), function);
    destination.reference().clear(function);
    function.branch_to_label(done);

    // 7: BoundFunction
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Function.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 8: ArgumentsObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Arguments.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 9: SymbolValue
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Symbol.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 10: BigIntValue (last arm falls through to `done`)
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::BigInt.tag(), function);
    destination.scalar().set_constant(0, function);

    function.instruction(&Instruction::End);
}

/// Single-type fast-path hint for compact guarded helper and IC-miss returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpectedEqKind {
    String,
    I31,
    Array,
    Function,
    Boolean,
}

/// Ultra-compact 1-check fast-path unpack for call sites with a dominant return
/// layout (12–20 bytes Wasm, zero safepoint on hit), branching to `slow` on any
/// other layout.
pub(crate) fn unpack_eqref_expected_or_branch(
    expected: ExpectedEqKind,
    source: &EqRefLocal,
    destination: &ValueLocals,
    slow: crate::LabelDepth,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let from = RefType::EQREF;
    match expected {
        ExpectedEqKind::String => {
            let ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
            let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
            let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
            let matched = function.label_depth();
            source.load(function);
            function.branch_on_cast_to_label(matched, from, latin1_ty);
            function.branch_on_cast_to_label(matched, from, utf16_ty);
            function.instruction(&Instruction::Drop);
            function.branch_to_label(slow);
            function.instruction(&Instruction::End);
            destination.reference().store(function);
            destination
                .tag()
                .set_constant(WasmRuntimeValueTag::String.tag(), function);
            destination.scalar().set_constant(0, function);
        }
        ExpectedEqKind::I31 => {
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                I31_NON_NULL,
            ))));
            let matched = function.label_depth();
            source.load(function);
            function.branch_on_cast_to_label(matched, from, I31_NON_NULL);
            function.instruction(&Instruction::Drop);
            function.branch_to_label(slow);
            function.instruction(&Instruction::End);
            function.instruction(&Instruction::I31GetS);
            function.instruction(&Instruction::F64ConvertI32S);
            function.instruction(&Instruction::I64ReinterpretF64);
            destination.scalar().store(function);
            destination
                .tag()
                .set_constant(WasmRuntimeValueTag::Number.tag(), function);
            destination.reference().clear(function);
        }
        ExpectedEqKind::Array => {
            let ty = schema.reference_type::<ArrayObject>(GcNullability::NonNullable);
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
            let matched = function.label_depth();
            source.load(function);
            function.branch_on_cast_to_label(matched, from, ty);
            function.instruction(&Instruction::Drop);
            function.branch_to_label(slow);
            function.instruction(&Instruction::End);
            destination.reference().store(function);
            destination
                .tag()
                .set_constant(WasmRuntimeValueTag::Array.tag(), function);
            destination.scalar().set_constant(0, function);
        }
        ExpectedEqKind::Function => {
            let ty = schema.reference_type::<FunctionObject>(GcNullability::NonNullable);
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
            let matched = function.label_depth();
            source.load(function);
            function.branch_on_cast_to_label(matched, from, ty);
            function.instruction(&Instruction::Drop);
            function.branch_to_label(slow);
            function.instruction(&Instruction::End);
            destination.reference().store(function);
            destination
                .tag()
                .set_constant(WasmRuntimeValueTag::Function.tag(), function);
            destination.scalar().set_constant(0, function);
        }
        ExpectedEqKind::Boolean => {
            function.instruction(&Instruction::Block(BlockType::Empty));
            let done = function.label_depth();
            source.load(function);
            let _ = schema.packed_true(function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::If(BlockType::Empty));
            destination.set_scalar(ScalarValue::Boolean(true), function);
            function.branch_to_label(done);
            function.instruction(&Instruction::End);
            source.load(function);
            let _ = schema.packed_false(function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::I32Eqz);
            function.branch_if_to_label(slow);
            destination.set_scalar(ScalarValue::Boolean(false), function);
            function.instruction(&Instruction::End);
        }
    }
}

/// Inline call-free fast-path unpack for hot P reads and call returns:
/// handles the 7 hottest payload kinds (`StringValue`, `i31`, `BoxedNumber`,
/// `OrdinaryObject`, `ArrayObject`, `FunctionObject`, `PackedPrimitive`) with
/// zero calls and zero GC safepoints, branching to `slow` only on rarer
/// reference kinds (`BoundFunction`, `ArgumentsObject`, `Symbol`, `BigInt`,
/// exotic objects).
pub(crate) fn unpack_eqref_inline_fast_or_branch(
    source: &EqRefLocal,
    destination: &ValueLocals,
    slow: crate::LabelDepth,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let from = RefType::EQREF;
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let boxed_num_ty = schema.reference_type::<BoxedNumber>(GcNullability::NonNullable);
    let ordinary_ty = schema.reference_type::<OrdinaryObject>(GcNullability::NonNullable);
    let array_ty = schema.reference_type::<ArrayObject>(GcNullability::NonNullable);
    let func_ty = schema.reference_type::<FunctionObject>(GcNullability::NonNullable);
    let prim_ty = schema.reference_type::<PackedPrimitive>(GcNullability::NonNullable);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();

    let targets = [
        string_ty,
        I31_NON_NULL,
        boxed_num_ty,
        ordinary_ty,
        array_ty,
        func_ty,
        prim_ty,
    ];
    let mut labels = Vec::with_capacity(targets.len());
    for &ty in targets.iter().rev() {
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
        labels.push((ty, function.label_depth()));
    }
    labels.reverse();

    source.load(function);
    let string_label = labels[0].1;
    function.branch_on_cast_to_label(string_label, from, latin1_ty);
    for &(ty, label) in &labels[1..] {
        function.branch_on_cast_to_label(label, from, ty);
    }
    function.branch_on_cast_to_label(string_label, from, utf16_ty);
    function.instruction(&Instruction::Drop);
    function.branch_to_label(slow);

    // 0: StringValue
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::String.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 1: i31ref -> Smi Number
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::I31GetS);
    function.instruction(&Instruction::F64ConvertI32S);
    function.instruction(&Instruction::I64ReinterpretF64);
    destination.scalar().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Number.tag(), function);
    destination.reference().clear(function);
    function.branch_to_label(done);

    // 2: BoxedNumber
    function.instruction(&Instruction::End);
    schema
        .field(BoxedNumberSchema::BITS)
        .read_top(GcStackReference::<BoxedNumber>::new(), function)
        .store_i64(destination.scalar(), function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Number.tag(), function);
    destination.reference().clear(function);
    function.branch_to_label(done);

    // 3: OrdinaryObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Object.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 4: ArrayObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Array.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 5: FunctionObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Function.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 6: PackedPrimitive (last arm falls through to `done`)
    function.instruction(&Instruction::End);
    let prim = schema
        .reserve_gc_local::<PackedPrimitive, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    schema
        .field(PackedPrimitiveSchema::TAG)
        .read(&prim, schema, function)
        .store(destination.tag(), function);
    schema
        .field(PackedPrimitiveSchema::SCALAR)
        .read(&prim, schema, function)
        .on_stack();
    function.instruction(&Instruction::I64ExtendI32U);
    destination.scalar().store(function);
    destination.reference().clear(function);
    prim.clear(function);

    function.instruction(&Instruction::End);
}

/// Cold bridge: unpacks a non-null `PackedEqValue` into a freshly allocated `StoredValue`.
pub(crate) fn unpack_eqref_to_stored_value(
    source: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<StoredValue> {
    let temp = schema.reserve_value_local(function);
    unpack_eqref_into_value(source, &temp, schema, function);
    let stored = schema
        .struct_type::<StoredValue>()
        .from_value(&temp, function);
    temp.clear(function);
    stored
}

/// Pushes an `i32` (`1` or `0`) testing whether `source` is `ref.null eq`,
/// `PACKED_UNDEFINED`, or `PACKED_NULL`.
pub(crate) fn emit_packed_eq_is_nullish(
    source: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    source.is_null(function);
    source.load(function);
    let _ = schema.packed_undefined(function);
    function.instruction(&Instruction::RefEq);
    function.instruction(&Instruction::I32Or);
    source.load(function);
    let _ = schema.packed_null(function);
    function.instruction(&Instruction::RefEq);
    function.instruction(&Instruction::I32Or);
}

/// Pushes an `i32` (`1` or `0`) implementing ECMAScript `ToBoolean` directly on
/// a non-null `PackedEqValue` (`eqref`) without unpacking to 3-lane `ValueLocals`.
/// Preserves exact IEEE-754 `-0.0`/`NaN`, `0n`, empty-string, and Annex B
/// `[[IsHTMLDDA]]` semantics.
pub(crate) fn emit_packed_eq_truthy_i32(
    source: &EqRefLocal,
    has_bigint: bool,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let from = RefType::EQREF;
    let prim_ty = schema.reference_type::<PackedPrimitive>(GcNullability::NonNullable);
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let boxed_num_ty = schema.reference_type::<BoxedNumber>(GcNullability::NonNullable);
    let func_ty = schema.reference_type::<FunctionObject>(GcNullability::NonNullable);

    let mut targets = Vec::with_capacity(if has_bigint { 6 } else { 5 });
    targets.push(prim_ty);
    targets.push(I31_NON_NULL);
    targets.push(string_ty);
    targets.push(boxed_num_ty);
    targets.push(func_ty);
    if has_bigint {
        targets.push(schema.reference_type::<BigIntValue>(GcNullability::NonNullable));
    }

    function.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
    let done = function.label_depth();

    let mut labels = Vec::with_capacity(targets.len());
    for &ty in targets.iter().rev() {
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
        labels.push((ty, function.label_depth()));
    }
    labels.reverse();

    source.load(function);
    let string_label = labels[2].1;
    for &(ty, label) in &labels {
        if ty == string_ty {
            function.branch_on_cast_to_label(label, from, latin1_ty);
        } else {
            function.branch_on_cast_to_label(label, from, ty);
        }
    }
    function.branch_on_cast_to_label(string_label, from, utf16_ty);
    // Every other JS reference (OrdinaryObject, ArrayObject, BoundFunction,
    // ArgumentsObject, SymbolValue, Map, Set, Proxy, etc.) is truthy.
    function.instruction(&Instruction::Drop);
    function.instruction(&Instruction::I32Const(1));
    function.branch_to_label(done);

    // 0: PackedPrimitive (undefined=0, null=0, false=0, true=1 in SCALAR)
    function.instruction(&Instruction::End);
    schema
        .field(PackedPrimitiveSchema::SCALAR)
        .read_top(GcStackReference::<PackedPrimitive>::new(), function)
        .on_stack();
    function.branch_to_label(done);

    // 1: i31ref (0 -> 0, nonzero -> 1)
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::I31GetS);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::I32Eqz);
    function.branch_to_label(done);

    // 2: StringValue (length != 0)
    function.instruction(&Instruction::End);
    crate::gc_types::emit_string_length_top_i32(
        GcStackReference::<StringValue>::new(),
        schema,
        function,
    );
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::I32Eqz);
    function.branch_to_label(done);

    // 3: BoxedNumber (f != 0.0 && f == f)
    function.instruction(&Instruction::End);
    let float_val = schema.reserve_f64_local(function);
    let _ = schema
        .field(BoxedNumberSchema::BITS)
        .read_top(GcStackReference::<BoxedNumber>::new(), function);
    function.instruction(&Instruction::F64ReinterpretI64);
    float_val.store(function);
    float_val.load(function);
    function.instruction(&Instruction::F64Const(wasm_encoder::Ieee64::from(0.0)));
    function.instruction(&Instruction::F64Ne);
    float_val.load(function);
    float_val.load(function);
    function.instruction(&Instruction::F64Eq);
    function.instruction(&Instruction::I32And);
    schema.release_f64_local(float_val, function);
    function.branch_to_label(done);

    // 4: FunctionObject (!IS_HTMLDDA)
    function.instruction(&Instruction::End);
    schema
        .field(FunctionObjectSchema::IS_HTMLDDA)
        .read_top(GcStackReference::<FunctionObject>::new(), function)
        .on_stack();
    function.instruction(&Instruction::I32Eqz);
    if has_bigint {
        function.branch_to_label(done);

        // 5: BigIntValue (limbs.length != 0)
        function.instruction(&Instruction::End);
        let _ = schema
            .field(BigIntValueSchema::LIMBS)
            .read_top(GcStackReference::<BigIntValue>::new(), function)
            .reference();
        function.instruction(&Instruction::ArrayLen);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Eqz);
    }

    function.instruction(&Instruction::End);
}
