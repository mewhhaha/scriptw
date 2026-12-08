//! Leaf loops over UTF-16 code units and bytes.
//!
//! A codec or a search that runs one of these loops inside its own large
//! body pays for that body's spilled locals on every unit. Each loop here is
//! the whole body of a registered runtime helper whose only operands are its
//! arrays and a few indices, so its state stays in registers. Scans return
//! the first index they did not handle, or `end`. Equality returns whether
//! the scan reached the end of the range. A loop writes only inside the range
//! its caller reserved, and the engine's array bounds checks guard every access.
use super::*;

const I16X8_LANES: i32 = 8;
const I16X8_SIMD_THRESHOLD: i32 = 2 * I16X8_LANES;
const I8X16_LANES: i32 = 16;
const I8X16_SIMD_THRESHOLD: i32 = 2 * I8X16_LANES;

const fn splat_u8(byte: u8) -> i128 {
    u128::from_ne_bytes([byte; 16]) as i128
}

const fn splat_u16(unit: u16) -> i128 {
    let lane = unit as u128;
    (lane
        | (lane << 16)
        | (lane << 32)
        | (lane << 48)
        | (lane << 64)
        | (lane << 80)
        | (lane << 96)
        | (lane << 112)) as i128
}

/// The scratch unit of one kernel loop.
struct KernelUnit(I32Local);

impl KernelUnit {
    fn reserve(schema: &RuntimeSchema, function: &mut Function) -> Self {
        Self(schema.reserve_i32_local(function))
    }
    fn release(self, schema: &RuntimeSchema, function: &mut Function) {
        schema.release_i32_local(self.0, function);
    }
}

fn increment(local: I32Local, function: &mut Function) {
    add_const(local, 1, function);
}

fn add_const(local: I32Local, delta: i32, function: &mut Function) {
    local.load(function);
    function.instruction(&Instruction::I32Const(delta));
    function.instruction(&Instruction::I32Add);
    local.store(function);
}

/// Loads 8 consecutive UTF-16 code units from `array[base..base + 8]` into `vector`.
fn emit_load_code_unit_x8(
    array: &GcLocal<CodeUnitArray>,
    base: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let code_units = schema.array_type::<CodeUnitArray>();
    // Wasm GC's scalar reads define the bounds and reference behavior.
    // Native lowering may combine the consecutive packed-element reads.
    function.instruction(&Instruction::V128Const(0));
    for lane in 0..I16X8_LANES as u8 {
        array.access(function);
        base.load(function);
        if lane != 0 {
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
        }
        code_units.emit_get(function);
        function.instruction(&Instruction::I16x8ReplaceLane(lane));
    }
    function.instruction(&Instruction::LocalSet(vector));
}

/// Loads 16 consecutive bytes from `array[base..base + 16]` into `vector`.
fn emit_load_byte_x16(
    array: &GcLocal<ByteArray>,
    base: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let bytes = schema.array_type::<ByteArray>();
    function.instruction(&Instruction::V128Const(0));
    for lane in 0..I8X16_LANES as u8 {
        array.access(function);
        base.load(function);
        if lane != 0 {
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
        }
        bytes.emit_get(function);
        function.instruction(&Instruction::I8x16ReplaceLane(lane));
    }
    function.instruction(&Instruction::LocalSet(vector));
}

/// Opens `block { loop {` for a nonempty `start..end`; an empty range skips
/// the loop. Inside the loop, depth 1 leaves it.
fn open_scan(start: I32Local, end: I32Local, function: &mut Function) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::Loop(BlockType::Empty));
}

/// Continues the loop while `start` is below `end`, with the one
/// conditional branch an iteration pays for the loop itself, and closes both
/// frames without pushing `start`.
fn close_scan_advance(start: I32Local, end: I32Local, function: &mut Function) {
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
}

/// Continues the loop while `start` is below `end`, with the one
/// conditional branch an iteration pays for the loop itself, closes both
/// frames and leaves `start` on the stack.
fn close_scan(start: I32Local, end: I32Local, function: &mut Function) {
    close_scan_advance(start, end, function);
    start.load(function);
}

/// Copies `units[start..end]` into `bytes[at..]` while each unit is ASCII,
/// one byte a unit, and leaves the index of the first unit not copied.
pub(crate) fn emit_ascii_narrow_kernel(
    units: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    bytes: &GcLocal<ByteArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let simd_done = function.label_depth();
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(simd_done);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    let vector = function.reserve_typed_local(ValType::V128);
    let byte_array = schema.array_type::<ByteArray>();
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    emit_load_code_unit_x8(units, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u16(0xFF80)));
    function.instruction(&Instruction::V128And);
    function.instruction(&Instruction::V128AnyTrue);
    function.branch_if_to_label(simd_done);

    for lane in 0..I16X8_LANES as u8 {
        bytes.access(function);
        at.load(function);
        if lane != 0 {
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
        }
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::I16x8ExtractLaneU(lane));
        byte_array.emit_set(function);
    }
    add_const(start, I16X8_LANES, function);
    add_const(at, I16X8_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    function.release_typed_local(vector);
    function.instruction(&Instruction::End);

    emit_ascii_narrow_scalar(units, start, end, bytes, at, schema, function);
}

fn emit_ascii_narrow_scalar(
    units: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    bytes: &GcLocal<ByteArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let unit = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<CodeUnitArray>()
        .read(units, start, schema, function)
        .store(unit.0, function);
    unit.0.load(function);
    function.instruction(&Instruction::I32Const(0x80));
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(1));
    schema.array_type::<ByteArray>().write(
        bytes,
        at,
        GcOperand::i32_local(unit.0),
        schema,
        function,
    );
    increment(start, function);
    increment(at, function);
    close_scan(start, end, function);
    unit.release(schema, function);
}

/// Copies `bytes[start..end]` into `units[at..]` while each byte is ASCII,
/// one unit a byte, and leaves the index of the first byte not copied.
/// `units` is a backing still private to its construction.
fn emit_ascii_widen_kernel(
    bytes: &GcLocal<ByteArray>,
    start: I32Local,
    end: I32Local,
    units: &GcLocal<CodeUnitArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let simd_done = function.label_depth();
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(simd_done);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    let vector = function.reserve_typed_local(ValType::V128);
    let code_units = schema.array_type::<CodeUnitArray>();
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    emit_load_byte_x16(bytes, start, vector, schema, function);
    // `i8x16.bitmask` extracts bit 7 of all 16 lanes: zero iff all 16 bytes < 0x80.
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::I8x16Bitmask);
    function.branch_if_to_label(simd_done);

    for lane in 0..I8X16_LANES as u8 {
        units.access(function);
        at.load(function);
        if lane != 0 {
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
        }
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::I8x16ExtractLaneU(lane));
        code_units.emit_set(function);
    }
    add_const(start, I8X16_LANES, function);
    add_const(at, I8X16_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    function.release_typed_local(vector);
    function.instruction(&Instruction::End);

    emit_ascii_widen_scalar(bytes, start, end, units, at, schema, function);
}

fn emit_ascii_widen_scalar(
    bytes: &GcLocal<ByteArray>,
    start: I32Local,
    end: I32Local,
    units: &GcLocal<CodeUnitArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let unit = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<ByteArray>()
        .read(bytes, start, schema, function)
        .store(unit.0, function);
    unit.0.load(function);
    function.instruction(&Instruction::I32Const(0x80));
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(1));
    // `array.set` checks the reference itself.
    units.access(function);
    at.load(function);
    unit.0.load(function);
    schema.array_type::<CodeUnitArray>().emit_set(function);
    increment(start, function);
    increment(at, function);
    close_scan(start, end, function);
    unit.release(schema, function);
}

/// Leaves the first index in `units[start..end]` that holds `unit`, or `end`.
pub(crate) fn emit_code_unit_find_kernel(
    units: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    unit: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let scalar_tail = function.label_depth();

    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(scalar_tail);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    // Short runs between separators often match within the first chunk.
    // Prove a longer miss before setting up SIMD vectors.
    let prefix_end = schema.reserve_i32_local(function);
    start.load(function);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32Add);
    prefix_end.store(function);
    emit_code_unit_find_scalar_advance(units, start, prefix_end, unit, schema, function);
    start.load(function);
    prefix_end.load(function);
    function.instruction(&Instruction::I32Ne);
    function.branch_if_to_label(done);
    schema.release_i32_local(prefix_end, function);

    let needle = function.reserve_typed_local(ValType::V128);
    let vector = function.reserve_typed_local(ValType::V128);
    let matches = schema.reserve_i32_local(function);
    unit.load(function);
    function.instruction(&Instruction::I16x8Splat);
    function.instruction(&Instruction::LocalSet(needle));

    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    emit_load_code_unit_x8(units, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::LocalGet(needle));
    function.instruction(&Instruction::I16x8Eq);
    function.instruction(&Instruction::I16x8Bitmask);
    matches.store(function);
    matches.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    matches.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    start.store(function);
    function.branch_to_label(done);
    function.instruction(&Instruction::End);
    add_const(start, I16X8_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);

    schema.release_i32_local(matches, function);
    function.release_typed_local(vector);
    function.release_typed_local(needle);
    function.instruction(&Instruction::End);

    emit_code_unit_find_scalar_advance(units, start, end, unit, schema, function);
    function.instruction(&Instruction::End);
    start.load(function);
}

fn emit_code_unit_find_scalar_advance(
    units: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    unit: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    open_scan(start, end, function);
    let _ = schema
        .array_type::<CodeUnitArray>()
        .read(units, start, schema, function);
    unit.load(function);
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::BrIf(1));
    increment(start, function);
    close_scan_advance(start, end, function);
}

/// Copies `source[start..end]` into `target[at..]` while QuoteJSONString
/// copies each unit as itself: at least U+0020, neither '"' nor '\\', and not
/// a surrogate. Leaves the index of the first unit not copied. `target` is an
/// accumulator backing, which no String aliases.
fn emit_json_plain_run_kernel(
    source: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    target: &GcLocal<CodeUnitArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let use_scalar = function.label_depth();

    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(use_scalar);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(use_scalar);

    // Scan-only 8-lane SIMD pass followed by one bulk `array.copy` of the plain span.
    let span_start = schema.reserve_i32_local(function);
    start.load(function);
    span_start.store(function);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let copy = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let tail = function.label_depth();

    let vector = function.reserve_typed_local(ValType::V128);
    let stops = schema.reserve_i32_local(function);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(tail);

    emit_load_code_unit_x8(source, start, vector, schema, function);
    // Stop on control (< 0x20), '"' (0x22), '\\' (0x5C), or surrogate (0xD800..=0xDFFF).
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u16(0x0020)));
    function.instruction(&Instruction::I16x8LtU);
    for escaped in [0x0022u16, 0x005Cu16] {
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::V128Const(splat_u16(escaped)));
        function.instruction(&Instruction::I16x8Eq);
        function.instruction(&Instruction::V128Or);
    }
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u16(0xF800)));
    function.instruction(&Instruction::V128And);
    function.instruction(&Instruction::V128Const(splat_u16(0xD800)));
    function.instruction(&Instruction::I16x8Eq);
    function.instruction(&Instruction::V128Or);
    function.instruction(&Instruction::I16x8Bitmask);
    stops.store(function);
    stops.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    stops.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    start.store(function);
    function.branch_to_label(copy);
    function.instruction(&Instruction::End);
    add_const(start, I16X8_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    schema.release_i32_local(stops, function);
    function.release_typed_local(vector);
    function.instruction(&Instruction::End);

    emit_json_plain_run_scalar_scan(source, start, end, schema, function);
    function.instruction(&Instruction::End);

    let count = schema.reserve_i32_local(function);
    start.load(function);
    span_start.load(function);
    function.instruction(&Instruction::I32Sub);
    count.store(function);
    count.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    emit_code_unit_copy(
        target,
        Some(at),
        source,
        Some(span_start),
        count,
        INLINE_CODE_UNIT_COPY_LIMIT,
        schema,
        function,
    );
    function.instruction(&Instruction::End);
    schema.release_i32_local(count, function);
    schema.release_i32_local(span_start, function);
    function.branch_to_label(done);
    function.instruction(&Instruction::End);

    emit_json_plain_run_scalar_copy(source, start, end, target, at, schema, function);
    function.instruction(&Instruction::End);
    start.load(function);
}

fn emit_json_plain_run_scalar_stop(
    unit: I32Local,
    stop: crate::LabelDepth,
    function: &mut Function,
) {
    // U+0020 through U+D7FF holds every common unit; the units outside it
    // are controls, surrogates and the plain units from U+E000.
    unit.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(0xd800 - 0x20));
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::If(BlockType::Empty));
    unit.load(function);
    function.instruction(&Instruction::I32Const(0xe000));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(stop);
    function.instruction(&Instruction::End);
    for escaped in [0x22, 0x5c] {
        unit.load(function);
        function.instruction(&Instruction::I32Const(escaped));
        function.instruction(&Instruction::I32Eq);
        function.branch_if_to_label(stop);
    }
}

fn emit_json_plain_run_scalar_scan(
    source: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let unit = KernelUnit::reserve(schema, function);
    function.instruction(&Instruction::Block(BlockType::Empty));
    let stop = function.label_depth();
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(stop);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    schema
        .array_type::<CodeUnitArray>()
        .read(source, start, schema, function)
        .store(unit.0, function);
    emit_json_plain_run_scalar_stop(unit.0, stop, function);
    increment(start, function);
    close_scan_advance(start, end, function);
    unit.release(schema, function);
}

fn emit_json_plain_run_scalar_copy(
    source: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    target: &GcLocal<CodeUnitArray>,
    at: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let unit = KernelUnit::reserve(schema, function);
    function.instruction(&Instruction::Block(BlockType::Empty));
    let stop = function.label_depth();
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(stop);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    schema
        .array_type::<CodeUnitArray>()
        .read(source, start, schema, function)
        .store(unit.0, function);
    emit_json_plain_run_scalar_stop(unit.0, stop, function);
    // `array.set` checks the reference itself.
    target.access(function);
    at.load(function);
    unit.0.load(function);
    schema.array_type::<CodeUnitArray>().emit_set(function);
    increment(start, function);
    increment(at, function);
    close_scan_advance(start, end, function);
    unit.release(schema, function);
}

/// Leaves the first control unit, quote, or backslash in `source[start..end]`,
/// or `end`. Surrogates are ordinary code units when parsing a JSON string.
pub(crate) fn emit_json_parse_plain_run_kernel(
    source: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(0));
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(0));

    let vector = function.reserve_typed_local(ValType::V128);
    let stops = schema.reserve_i32_local(function);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    emit_load_code_unit_x8(source, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u16(0x0020)));
    function.instruction(&Instruction::I16x8LtU);
    for escaped in [0x0022u16, 0x005Cu16] {
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::V128Const(splat_u16(escaped)));
        function.instruction(&Instruction::I16x8Eq);
        function.instruction(&Instruction::V128Or);
    }
    function.instruction(&Instruction::I16x8Bitmask);
    stops.store(function);
    stops.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    stops.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    function.instruction(&Instruction::Return);
    function.instruction(&Instruction::End);
    add_const(start, I16X8_LANES, function);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    schema.release_i32_local(stops, function);
    function.release_typed_local(vector);

    emit_json_parse_scalar_run(source, start, end, schema, function);
}

fn emit_json_parse_scalar_run(
    source: &GcLocal<CodeUnitArray>,
    start: I32Local,
    end: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let unit = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<CodeUnitArray>()
        .read(source, start, schema, function)
        .store(unit.0, function);
    unit.0.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(1));
    for escaped in [0x22, 0x5c] {
        unit.0.load(function);
        function.instruction(&Instruction::I32Const(escaped));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::BrIf(1));
    }
    increment(start, function);
    close_scan(start, end, function);
    unit.release(schema, function);
}

/// Leaves `1` if the `length` units at `left[left_start..]` and `right[right_start..]` match.
pub(crate) fn emit_code_unit_equal_kernel(
    left: &GcLocal<CodeUnitArray>,
    left_start: I32Local,
    right: &GcLocal<CodeUnitArray>,
    right_start: I32Local,
    length: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let left_index = schema.reserve_i32_local(function);
    let right_index = schema.reserve_i32_local(function);
    let remaining = schema.reserve_i32_local(function);
    left_start.load(function);
    left_index.store(function);
    right_start.load(function);
    right_index.store(function);
    length.load(function);
    remaining.store(function);

    function.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
    let done = function.label_depth();

    function.instruction(&Instruction::Block(BlockType::Empty));
    let scalar_tail = function.label_depth();
    remaining.load(function);
    function.instruction(&Instruction::I32Const(I16X8_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    let lhs_vec = function.reserve_typed_local(ValType::V128);
    let rhs_vec = function.reserve_typed_local(ValType::V128);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    remaining.load(function);
    function.instruction(&Instruction::I32Const(I16X8_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    emit_load_code_unit_x8(left, left_index, lhs_vec, schema, function);
    emit_load_code_unit_x8(right, right_index, rhs_vec, schema, function);
    function.instruction(&Instruction::LocalGet(lhs_vec));
    function.instruction(&Instruction::LocalGet(rhs_vec));
    function.instruction(&Instruction::V128Xor);
    function.instruction(&Instruction::V128AnyTrue);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::I32Const(0));
    function.branch_to_label(done);
    function.instruction(&Instruction::End);
    add_const(left_index, I16X8_LANES, function);
    add_const(right_index, I16X8_LANES, function);
    add_const(remaining, -I16X8_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    function.release_typed_local(rhs_vec);
    function.release_typed_local(lhs_vec);
    function.instruction(&Instruction::End);

    function.instruction(&Instruction::Block(BlockType::Empty));
    remaining.load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let _ = schema
        .array_type::<CodeUnitArray>()
        .read(left, left_index, schema, function);
    let _ = schema
        .array_type::<CodeUnitArray>()
        .read(right, right_index, schema, function);
    function.instruction(&Instruction::I32Ne);
    function.instruction(&Instruction::BrIf(1));
    increment(left_index, function);
    increment(right_index, function);
    add_const(remaining, -1, function);
    remaining.load(function);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    remaining.load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::End);

    schema.release_i32_local(remaining, function);
    schema.release_i32_local(right_index, function);
    schema.release_i32_local(left_index, function);
}

/// Leaves `1` if the `length` bytes at `left[left_start..]` and `right[right_start..]` match.
pub(crate) fn emit_latin1_equal_kernel(
    left: &GcLocal<ByteArray>,
    left_start: I32Local,
    right: &GcLocal<ByteArray>,
    right_start: I32Local,
    length: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let left_index = schema.reserve_i32_local(function);
    let right_index = schema.reserve_i32_local(function);
    let remaining = schema.reserve_i32_local(function);
    left_start.load(function);
    left_index.store(function);
    right_start.load(function);
    right_index.store(function);
    length.load(function);
    remaining.store(function);

    function.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
    let done = function.label_depth();

    function.instruction(&Instruction::Block(BlockType::Empty));
    let scalar_tail = function.label_depth();
    remaining.load(function);
    function.instruction(&Instruction::I32Const(I8X16_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    let lhs_vec = function.reserve_typed_local(ValType::V128);
    let rhs_vec = function.reserve_typed_local(ValType::V128);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    remaining.load(function);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    emit_load_byte_x16(left, left_index, lhs_vec, schema, function);
    emit_load_byte_x16(right, right_index, rhs_vec, schema, function);
    function.instruction(&Instruction::LocalGet(lhs_vec));
    function.instruction(&Instruction::LocalGet(rhs_vec));
    function.instruction(&Instruction::V128Xor);
    function.instruction(&Instruction::V128AnyTrue);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::I32Const(0));
    function.branch_to_label(done);
    function.instruction(&Instruction::End);
    add_const(left_index, I8X16_LANES, function);
    add_const(right_index, I8X16_LANES, function);
    add_const(remaining, -I8X16_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    function.release_typed_local(rhs_vec);
    function.release_typed_local(lhs_vec);
    function.instruction(&Instruction::End);

    function.instruction(&Instruction::Block(BlockType::Empty));
    remaining.load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let _ = schema
        .array_type::<ByteArray>()
        .read(left, left_index, schema, function);
    let _ = schema
        .array_type::<ByteArray>()
        .read(right, right_index, schema, function);
    function.instruction(&Instruction::I32Ne);
    function.instruction(&Instruction::BrIf(1));
    increment(left_index, function);
    increment(right_index, function);
    add_const(remaining, -1, function);
    remaining.load(function);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    remaining.load(function);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::End);

    schema.release_i32_local(remaining, function);
    schema.release_i32_local(right_index, function);
    schema.release_i32_local(left_index, function);
}

/// Unconditionally widens `bytes[start..end]` (0..=255) into `units[at..]`.
pub(crate) fn emit_latin1_widen_helper_body(
    parameters: &crate::runtime_helpers::Latin1WidenParameters,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let bytes = &parameters.bytes;
    let start = parameters.start;
    let end = parameters.end;
    let units = &parameters.units;
    let at = parameters.at;

    function.instruction(&Instruction::Block(BlockType::Empty));
    let simd_done = function.label_depth();
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(simd_done);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    let vector = function.reserve_typed_local(ValType::V128);
    let code_units = schema.array_type::<CodeUnitArray>();
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(simd_done);

    emit_load_byte_x16(bytes, start, vector, schema, function);
    for lane in 0..I8X16_LANES as u8 {
        units.access(function);
        at.load(function);
        if lane != 0 {
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
        }
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::I8x16ExtractLaneU(lane));
        code_units.emit_set(function);
    }
    add_const(start, I8X16_LANES, function);
    add_const(at, I8X16_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    function.release_typed_local(vector);
    function.instruction(&Instruction::End);

    let byte_array = schema.array_type::<ByteArray>();
    let code_units = schema.array_type::<CodeUnitArray>();
    open_scan(start, end, function);
    units.access(function);
    at.load(function);
    bytes.access(function);
    start.load(function);
    byte_array.emit_get(function);
    code_units.emit_set(function);
    increment(start, function);
    increment(at, function);
    close_scan_advance(start, end, function);
}

/// Leaves the first index of `byte` in `bytes[start..end]`, or `end`.
pub(crate) fn emit_latin1_find_kernel(
    bytes: &GcLocal<ByteArray>,
    start: I32Local,
    end: I32Local,
    byte: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let scalar_tail = function.label_depth();

    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(done);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    let needle = function.reserve_typed_local(ValType::V128);
    let vector = function.reserve_typed_local(ValType::V128);
    let matches = schema.reserve_i32_local(function);
    byte.load(function);
    function.instruction(&Instruction::I8x16Splat);
    function.instruction(&Instruction::LocalSet(needle));

    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(scalar_tail);

    emit_load_byte_x16(bytes, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::LocalGet(needle));
    function.instruction(&Instruction::I8x16Eq);
    function.instruction(&Instruction::I8x16Bitmask);
    matches.store(function);
    matches.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    matches.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    start.store(function);
    function.branch_to_label(done);
    function.instruction(&Instruction::End);
    add_const(start, I8X16_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);

    schema.release_i32_local(matches, function);
    function.release_typed_local(vector);
    function.release_typed_local(needle);
    function.instruction(&Instruction::End);

    open_scan(start, end, function);
    let _ = schema
        .array_type::<ByteArray>()
        .read(bytes, start, schema, function);
    byte.load(function);
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::BrIf(1));
    increment(start, function);
    close_scan_advance(start, end, function);
    function.instruction(&Instruction::End);
    start.load(function);
}

/// Copies `source[start..end]` into `target[at..]` while every Latin-1 byte is
/// JSON-plain (`>= 0x20`, not `"` and not `\`), returning the stopped source index.
pub(crate) fn emit_json_plain_run_latin1_helper_body(
    parameters: &crate::runtime_helpers::JsonPlainRunLatin1Parameters,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let source = &parameters.source;
    let start = parameters.start;
    let end = parameters.end;
    let target = &parameters.target;
    let at = parameters.at;

    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let use_scalar = function.label_depth();

    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(use_scalar);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_SIMD_THRESHOLD));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(use_scalar);

    let span_start = schema.reserve_i32_local(function);
    start.load(function);
    span_start.store(function);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let copy = function.label_depth();
    function.instruction(&Instruction::Block(BlockType::Empty));
    let tail = function.label_depth();

    let vector = function.reserve_typed_local(ValType::V128);
    let stops = schema.reserve_i32_local(function);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let simd_loop = function.label_depth();
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.branch_if_to_label(tail);

    emit_load_byte_x16(source, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u8(0x20)));
    function.instruction(&Instruction::I8x16LtU);
    for escaped in [b'"', b'\\'] {
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::V128Const(splat_u8(escaped)));
        function.instruction(&Instruction::I8x16Eq);
        function.instruction(&Instruction::V128Or);
    }
    function.instruction(&Instruction::I8x16Bitmask);
    stops.store(function);
    stops.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    stops.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    start.store(function);
    function.branch_to_label(copy);
    function.instruction(&Instruction::End);
    add_const(start, I8X16_LANES, function);
    function.branch_to_label(simd_loop);
    function.instruction(&Instruction::End);
    schema.release_i32_local(stops, function);
    function.release_typed_local(vector);
    function.instruction(&Instruction::End);

    // Scalar tail scan
    let byte = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<ByteArray>()
        .read(source, start, schema, function)
        .store(byte.0, function);
    byte.0.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(1));
    for escaped in [0x22, 0x5c] {
        byte.0.load(function);
        function.instruction(&Instruction::I32Const(escaped));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::BrIf(1));
    }
    increment(start, function);
    close_scan_advance(start, end, function);
    byte.release(schema, function);
    function.instruction(&Instruction::End);

    let count = schema.reserve_i32_local(function);
    start.load(function);
    span_start.load(function);
    function.instruction(&Instruction::I32Sub);
    count.store(function);
    count.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    emit_byte_copy(
        target,
        Some(at),
        source,
        Some(span_start),
        count,
        INLINE_CODE_UNIT_COPY_LIMIT,
        schema,
        function,
    );
    function.instruction(&Instruction::End);
    schema.release_i32_local(count, function);
    schema.release_i32_local(span_start, function);
    function.branch_to_label(done);
    function.instruction(&Instruction::End);

    // Short scalar copy path
    let byte = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<ByteArray>()
        .read(source, start, schema, function)
        .store(byte.0, function);
    byte.0.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(1));
    for escaped in [0x22, 0x5c] {
        byte.0.load(function);
        function.instruction(&Instruction::I32Const(escaped));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::BrIf(1));
    }
    target.access(function);
    at.load(function);
    byte.0.load(function);
    schema.array_type::<ByteArray>().emit_set(function);
    increment(start, function);
    increment(at, function);
    close_scan_advance(start, end, function);
    byte.release(schema, function);
    function.instruction(&Instruction::End);
    start.load(function);
}

/// Leaves the first control byte, quote, or backslash in `source[start..end]`, or `end`.
pub(crate) fn emit_json_parse_plain_run_latin1_kernel(
    source: &GcLocal<ByteArray>,
    start: I32Local,
    end: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    start.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(0));
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(0));

    let vector = function.reserve_typed_local(ValType::V128);
    let stops = schema.reserve_i32_local(function);
    function.instruction(&Instruction::Loop(BlockType::Empty));
    emit_load_byte_x16(source, start, vector, schema, function);
    function.instruction(&Instruction::LocalGet(vector));
    function.instruction(&Instruction::V128Const(splat_u8(0x20)));
    function.instruction(&Instruction::I8x16LtU);
    for escaped in [b'"', b'\\'] {
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::V128Const(splat_u8(escaped)));
        function.instruction(&Instruction::I8x16Eq);
        function.instruction(&Instruction::V128Or);
    }
    function.instruction(&Instruction::I8x16Bitmask);
    stops.store(function);
    stops.load(function);
    function.instruction(&Instruction::If(BlockType::Empty));
    start.load(function);
    stops.load(function);
    function.instruction(&Instruction::I32Ctz);
    function.instruction(&Instruction::I32Add);
    function.instruction(&Instruction::Return);
    function.instruction(&Instruction::End);
    add_const(start, I8X16_LANES, function);
    end.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(I8X16_LANES));
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    schema.release_i32_local(stops, function);
    function.release_typed_local(vector);

    let byte = KernelUnit::reserve(schema, function);
    open_scan(start, end, function);
    schema
        .array_type::<ByteArray>()
        .read(source, start, schema, function)
        .store(byte.0, function);
    byte.0.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32LtU);
    function.instruction(&Instruction::BrIf(1));
    for escaped in [0x22, 0x5c] {
        byte.0.load(function);
        function.instruction(&Instruction::I32Const(escaped));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::BrIf(1));
    }
    increment(start, function);
    close_scan(start, end, function);
    byte.release(schema, function);
}

/// The two kernels that write code units, as helper bodies. Their callers are
/// the construction and accumulator owners below, which alone hold a backing
/// no String aliases.
pub(crate) fn emit_ascii_widen_helper_body(
    parameters: &crate::runtime_helpers::AsciiWidenParameters,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    emit_ascii_widen_kernel(
        &parameters.bytes,
        parameters.start,
        parameters.end,
        &parameters.units,
        parameters.at,
        schema,
        function,
    );
}

pub(crate) fn emit_json_plain_run_helper_body(
    parameters: &crate::runtime_helpers::JsonPlainRunParameters,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    emit_json_plain_run_kernel(
        &parameters.source,
        parameters.start,
        parameters.end,
        &parameters.target,
        parameters.at,
        schema,
        function,
    );
}

impl StringConstruction {
    /// Writes `bytes[start..end]` at `written` while each byte is ASCII and
    /// advances both indices past the bytes written. The caller's backing
    /// has room for one unit a remaining byte.
    pub(crate) fn widen_ascii_from(
        &self,
        written: I32Local,
        bytes: &GcLocal<ByteArray>,
        start: I32Local,
        end: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let stopped = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::AsciiWidenArguments::new(
                    bytes,
                    start,
                    end,
                    &self.units,
                    written,
                ),
                base,
                function,
            )
            .store(stopped, function);
        advance(written, start, stopped, function);
        schema.release_i32_local(stopped, function);
    }

    /// Copies `source[source_offset..source_offset+length]` into `self.units[at..]`
    /// while every unit is plain for QuoteJSONString, returning the stopped source index.
    pub(crate) fn copy_json_plain_run_range(
        &self,
        at: I32Local,
        source: &GcLocal<CodeUnitArray>,
        source_offset: I32Local,
        length: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> I32Local {
        let end = schema.reserve_i32_local(function);
        source_offset.load(function);
        length.load(function);
        function.instruction(&Instruction::I32Add);
        end.store(function);
        let stopped = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::JsonPlainRunArguments::new(
                    source,
                    source_offset,
                    end,
                    &self.units,
                    at,
                ),
                base,
                function,
            )
            .store(stopped, function);
        schema.release_i32_local(end, function);
        stopped
    }

    /// Copies `source[0..length]` into `self.units[at..]` while every unit is
    /// plain for QuoteJSONString, returning the stopped source index.
    pub(crate) fn copy_json_plain_run(
        &self,
        at: I32Local,
        source: &GcLocal<CodeUnitArray>,
        length: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> I32Local {
        let start = schema.reserve_i32_local(function);
        start.set_constant(0, function);
        let stopped =
            self.copy_json_plain_run_range(at, source, start, length, base, schema, function);
        schema.release_i32_local(start, function);
        stopped
    }
}

impl Latin1StringConstruction {
    /// Copies `source[source_offset..source_offset+length]` into `self.bytes[at..]`
    /// while every Latin-1 byte is plain for QuoteJSONString, returning the stopped source index.
    pub(crate) fn copy_json_plain_run_range(
        &self,
        at: I32Local,
        source: &GcLocal<ByteArray>,
        source_offset: I32Local,
        length: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> I32Local {
        let end = schema.reserve_i32_local(function);
        source_offset.load(function);
        length.load(function);
        function.instruction(&Instruction::I32Add);
        end.store(function);
        let stopped = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::JsonPlainRunLatin1Arguments::new(
                    source,
                    source_offset,
                    end,
                    &self.bytes,
                    at,
                ),
                base,
                function,
            )
            .store(stopped, function);
        schema.release_i32_local(end, function);
        stopped
    }
}

impl StringAccumulatorCursor {
    /// Appends `source[start..end]` while QuoteJSONString copies each unit as
    /// itself and advances `start` past the units appended. Caller must have
    /// already widened the cursor to UTF-16 and reserved room for `end - start`.
    pub(crate) fn append_json_plain_run(
        &self,
        source: &GcLocal<CodeUnitArray>,
        start: I32Local,
        end: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let target = schema.reserve_gc_local(function).initialize(
            self.units()
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        let stopped = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::JsonPlainRunArguments::new(
                    source,
                    start,
                    end,
                    &target,
                    self.length(),
                ),
                base,
                function,
            )
            .store(stopped, function);
        target.clear(function);
        advance(self.length(), start, stopped, function);
        schema.release_i32_local(stopped, function);
    }

    /// Appends `source[start..end]` while QuoteJSONString copies each Latin-1
    /// byte as itself into the Latin-1 accumulator backing (16B SIMD) and
    /// advances `start`. Caller must have proved Latin-1 mode (`bytes != null`)
    /// and reserved room for `end - start`.
    pub(crate) fn append_json_plain_run_latin1(
        &self,
        source: &GcLocal<ByteArray>,
        start: I32Local,
        end: I32Local,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let target = schema.reserve_gc_local(function).initialize(
            self.bytes()
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        let stopped = schema.reserve_i32_local(function);
        schema
            .call_helper(
                crate::runtime_helpers::JsonPlainRunLatin1Arguments::new(
                    source,
                    start,
                    end,
                    &target,
                    self.length(),
                ),
                base,
                function,
            )
            .store(stopped, function);
        target.clear(function);
        advance(self.length(), start, stopped, function);
        schema.release_i32_local(stopped, function);
    }
}

/// `written += stopped - start; start = stopped`.
fn advance(written: I32Local, start: I32Local, stopped: I32Local, function: &mut Function) {
    written.load(function);
    stopped.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Add);
    written.store(function);
    stopped.load(function);
    start.store(function);
}
