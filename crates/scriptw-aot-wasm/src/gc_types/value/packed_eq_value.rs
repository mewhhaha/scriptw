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

/// Packs a live 3-lane `ValueLocals` into a non-null `EqRefLocal`.
pub(crate) fn pack_value_to_eqref(
    value: &ValueLocals,
    destination: &EqRefLocal,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    // Tags >= String (4..=10) are all direct non-null GC reference values.
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
    function.instruction(&Instruction::I32GeS);
    function.instruction(&Instruction::If(BlockType::Empty));
    destination.copy_from(value.reference(), function);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Empty));
    pack_number_bits_to_eqref(value.scalar(), destination, schema, function);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Empty));
    value.scalar().load(function);
    function.instruction(&Instruction::I64Eqz);
    function.instruction(&Instruction::If(BlockType::Empty));
    let _ = schema.packed_false(function);
    destination.store(function);
    function.instruction(&Instruction::Else);
    let _ = schema.packed_true(function);
    destination.store(function);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::If(BlockType::Empty));
    let _ = schema.packed_undefined(function);
    destination.store(function);
    function.instruction(&Instruction::Else);
    let _ = schema.packed_null(function);
    destination.store(function);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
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
    let targets = [
        I31_NON_NULL,
        string_ty,
        boxed_num_ty,
        ordinary_ty,
        prim_ty,
        array_ty,
        func_ty,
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
    for &(ty, label) in &labels {
        function.branch_on_cast_to_label(label, from, ty);
    }

    // Fallback: any other JavaScriptObject subtype (Map, Set, Proxy, Date, etc.).
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Object.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 0: i31ref -> Smi Number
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

    // 1: StringValue
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::String.tag(), function);
    destination.scalar().set_constant(0, function);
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

    // 4: PackedPrimitive (undefined / null / false / true)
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

    // 5: ArrayObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Array.tag(), function);
    destination.scalar().set_constant(0, function);
    function.branch_to_label(done);

    // 6: FunctionObject
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::Function.tag(), function);
    destination.scalar().set_constant(0, function);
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

/// Inline call-free fast-path unpack for speculative P reads (`raw_numeric_array_read`):
/// handles the 5 hottest payload kinds (`i31`, `StringValue`, `BoxedNumber`,
/// `OrdinaryObject`, `PackedPrimitive`) with zero calls and zero `FunctionObject`
/// casts, branching to `slow` on rarer reference kinds so the caller falls back
/// to the full runtime helper.
pub(crate) fn unpack_eqref_inline_fast_or_branch(
    source: &EqRefLocal,
    destination: &ValueLocals,
    slow: crate::LabelDepth,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let from = RefType::EQREF;
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let boxed_num_ty = schema.reference_type::<BoxedNumber>(GcNullability::NonNullable);
    let ordinary_ty = schema.reference_type::<OrdinaryObject>(GcNullability::NonNullable);
    let prim_ty = schema.reference_type::<PackedPrimitive>(GcNullability::NonNullable);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();

    let targets = [I31_NON_NULL, string_ty, boxed_num_ty, ordinary_ty, prim_ty];
    let mut labels = Vec::with_capacity(targets.len());
    for &ty in targets.iter().rev() {
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(ty))));
        labels.push((ty, function.label_depth()));
    }
    labels.reverse();

    source.load(function);
    for &(ty, label) in &labels {
        function.branch_on_cast_to_label(label, from, ty);
    }
    function.instruction(&Instruction::Drop);
    function.branch_to_label(slow);

    // 0: i31ref -> Smi Number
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

    // 1: StringValue
    function.instruction(&Instruction::End);
    destination.reference().store(function);
    destination
        .tag()
        .set_constant(WasmRuntimeValueTag::String.tag(), function);
    destination.scalar().set_constant(0, function);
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

    // 4: PackedPrimitive (last arm falls through to `done`)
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
