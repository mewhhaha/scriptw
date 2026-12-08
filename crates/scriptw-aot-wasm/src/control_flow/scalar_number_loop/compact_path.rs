//! Static own-data paths are validated across the complete read-only region.
mod cyclic_key;
use cyclic_key::{CyclicKeyBorrow, CyclicReadKey};
mod dictionary;
mod projection;
use super::invariant_imul::CachedRuntimeName;
use super::*;
use crate::data::PooledLiteralDomain;
use dictionary::DictionaryScratch;
use projection::RowProjection;

#[derive(PartialEq, Eq)]
pub(super) enum CachedReadName {
    Runtime(CachedRuntimeName),
    Program(
        ProgramLiteralIndex,
        crate::runtime_helpers::RuntimeHelperFunctionBase,
    ),
}

impl CachedReadName {
    pub(super) fn new(builder: &FunctionBuilder<'_>, name: &str) -> Option<Self> {
        let index = builder.strings.pooled_string_index(name).ok()?;
        Some(match builder.strings.pooled_string_domain(index).ok()? {
            PooledLiteralDomain::Runtime(_) => {
                Self::Runtime(CachedRuntimeName::new(name, builder.strings)?)
            }
            PooledLiteralDomain::Program(index) => {
                Self::Program(index, builder.runtime_helper_base().ok()?)
            }
        })
    }

    /// A P literal is the source's own name and resolves at its first use,
    /// as any read of it would. A missing R cache entry declines; this guard
    /// never resolves an R name or allocates one merely to speculate.
    fn cached(
        &self,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) -> GcLocal<StringValue, Nullable> {
        let s = builder.runtime_schema();
        match self {
            Self::Program(index, base) => s.reserve_gc_local(function).initialize(
                builder
                    .current_program()
                    .literal(s, *index, *base, function)
                    .nullable(),
                function,
            ),
            Self::Runtime(name) => name.cached(builder, function),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct CompactPathId(usize);

impl CompactPathId {
    pub(super) fn new(index: usize) -> Self {
        Self(index)
    }
}

/// These are the complete first-batch paths, not a general property evaluator.
#[derive(PartialEq, Eq)]
pub(super) enum CompactReadPath {
    Number(CachedReadName),
    CyclicNumber(CyclicReadKey),
    StringLength(CachedReadName),
    ArrayNumber(CachedReadName, LocalBindingId),
}

impl CompactReadPath {
    pub(super) fn new<'a>(
        builder: &FunctionBuilder<'_>,
        read: PropertyReadView<'a>,
        counter: LocalBindingId,
    ) -> Option<(Self, &'a TypedExpr)> {
        if matches!(
            read.key,
            dense_array::ReadKey::Length | dense_array::ReadKey::StaticString("length")
        ) {
            if let Some(inner) = PropertyReadView::of(read.target) {
                if let dense_array::ReadKey::StaticString(name) = inner.key {
                    return Some((
                        Self::StringLength(CachedReadName::new(builder, name)?),
                        inner.target,
                    ));
                }
            }
        }
        if let dense_array::ReadKey::StaticString(name) = read.key {
            return Some((
                Self::Number(CachedReadName::new(builder, name)?),
                read.target,
            ));
        }
        if let dense_array::ReadKey::Computed(key) = read.key {
            if let Some(key) = CyclicReadKey::new(builder, key, counter) {
                return Some((Self::CyclicNumber(key), read.target));
            }
        }
        let dense_array::ReadKey::Computed(index) = read.key else {
            return None;
        };
        let index = dense_array::private_local(builder, index)?;
        let inner = PropertyReadView::of(read.target)?;
        let dense_array::ReadKey::StaticString(name) = inner.key else {
            return None;
        };
        let row = inner.target;
        Some((
            Self::ArrayNumber(CachedReadName::new(builder, name)?, index),
            row,
        ))
    }

    pub(super) fn input(&self) -> Option<LocalBindingId> {
        match self {
            Self::Number(_) | Self::StringLength(_) | Self::CyclicNumber(_) => None,
            Self::ArrayNumber(_, index) => Some(*index),
        }
    }

    fn name(&self) -> Option<&CachedReadName> {
        match self {
            Self::Number(name) | Self::StringLength(name) | Self::ArrayNumber(name, _) => {
                Some(name)
            }
            Self::CyclicNumber(_) => None,
        }
    }

    pub(super) fn cyclic_key(&self) -> Option<&CyclicReadKey> {
        match self {
            Self::CyclicNumber(key) => Some(key),
            _ => None,
        }
    }

    fn tag(&self) -> WasmRuntimeValueTag {
        match self {
            Self::Number(_) | Self::CyclicNumber(_) => WasmRuntimeValueTag::Number,
            Self::StringLength(_) => WasmRuntimeValueTag::String,
            Self::ArrayNumber(_, _) => WasmRuntimeValueTag::Array,
        }
    }
}

/// Borrow the canonical table/shape and checked slot/column metadata. The
/// optional source alias is published from this same table at the completed
/// prefix exit; no projected objects or extra retained-row roots are needed.
pub(super) struct CompactPathBorrow<'a> {
    paths: &'a [CompactReadPath],
    values: GcLocal<PackedValueTable, Nullable>,
    shape: GcLocal<CompactDataShape, Nullable>,
    storage_kind: I32Local,
    names: Vec<GcLocal<StringValue, Nullable>>,
    slots: Vec<I32Local>,
    columns: Vec<Option<I32Local>>,
    numbers: Vec<F64Local>,
    int32s: Vec<I32Local>,
    row_alias: Option<LocalBindingId>,
    projection: Option<RowProjection>,
}

impl<'a> CompactPathBorrow<'a> {
    pub(super) fn new(
        paths: &'a [CompactReadPath],
        row_alias: Option<LocalBindingId>,
        projection_period: Option<u32>,
        integer_rows: bool,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Self {
        let s = builder.runtime_schema();
        let storage_kind = s.reserve_i32_local(function);
        storage_kind.set_constant(RowStorageKind::Inline as i32, function);
        Self {
            paths,
            row_alias,
            projection: RowProjection::new(
                projection_period,
                paths,
                integer_rows,
                builder,
                function,
            ),
            values: s.reserve_gc_local(function).initialize_null(s, function),
            shape: s.reserve_gc_local(function).initialize_null(s, function),
            storage_kind,
            names: paths
                .iter()
                .map(|_| s.reserve_gc_local(function).initialize_null(s, function))
                .collect(),
            slots: paths
                .iter()
                .map(|_| s.reserve_i32_local(function))
                .collect(),
            columns: paths
                .iter()
                .map(|path| path.input().map(|_| s.reserve_i32_local(function)))
                .collect(),
            numbers: paths
                .iter()
                .map(|_| s.reserve_f64_local(function))
                .collect(),
            int32s: paths
                .iter()
                .filter(|_| integer_rows)
                .map(|_| s.reserve_i32_local(function))
                .collect(),
        }
    }

    pub(super) fn capture(
        &self,
        array: &GcLocal<ArrayObject, Nullable>,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        self.values.replace(
            s.field(ArrayObjectSchema::VALUES)
                .read(array, s, function)
                .reference(),
            function,
        );
    }

    pub(super) fn emit_capacity(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        s.array_type::<PackedValueTable>()
            .length(&self.values, s, function);
    }

    pub(super) fn missing(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        self.values
            .load(builder.runtime_schema(), function)
            .is_null(function);
    }

    /// The scalar entry guard owns Number/initialization and the sealed plan
    /// excludes writes to each column throughout test/body/update.
    pub(super) fn capture_columns(
        &self,
        builder: &FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        for (path, column) in self.paths.iter().zip(&self.columns) {
            if let (Some(id), Some(column)) = (path.input(), column) {
                let s = builder.runtime_schema();
                let owned_bits = builder.local_binding(id).is_packed().then(|| {
                    let bits = s.reserve_i64_local(function);
                    builder.emit_read_local_binding_scalar_number_bits(id, bits, function);
                    bits
                });
                let bits = match owned_bits {
                    Some(bits) => bits,
                    None => builder
                        .local_binding(id)
                        .unboxed_value()
                        .expect("unboxed local binding")
                        .scalar(),
                };
                // The enclosing scalar guard establishes Number/initialization.
                for (bound, op) in [
                    (0.0, Instruction::F64Ge),
                    ((1 << 20) as f64, Instruction::F64Le),
                ] {
                    bits.load(function);
                    function.instruction(&Instruction::F64ReinterpretI64);
                    function.instruction(&Instruction::F64Const(Ieee64::from(bound)));
                    function.instruction(&op);
                    function.instruction(&Instruction::I32Eqz);
                    builder.emit_branch_if_to_target(declined, function);
                }
                bits.load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                bits.load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                function.instruction(&Instruction::F64Trunc);
                function.instruction(&Instruction::F64Ne);
                builder.emit_branch_if_to_target(declined, function);
                bits.load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                function.instruction(&Instruction::I32TruncSatF64U);
                column.store(function);
                if let Some(bits) = owned_bits {
                    s.release_i64_local(bits, function);
                }
            }
        }
    }

    /// Positive-trip admission prepares the first complete row exactly once.
    /// Only the returned owner can emit established-shape next-row guards.
    pub(super) fn prepare_loop(
        &self,
        slot: I32Local,
        length: I64Local,
        mask: Option<u32>,
        done: ControlTarget,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Result<PreparedCompactRows<'_, 'a>, EmitError> {
        let prepared = PreparedCompactRows {
            rows: self,
            slot,
            length,
            mask,
            done,
        };
        prepared.guard_bound(builder, function);
        if self.projection.is_some() {
            self.prepare_projection(slot, length, done, builder, function)?;
            self.read_projected_row(slot, false, builder, function);
        } else {
            prepared.guard_row(RowSetup::First, builder, function);
        }
        Ok(prepared)
    }

    pub(super) fn prepare_projection(
        &self,
        slot: I32Local,
        length: I64Local,
        decline: ControlTarget,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let projection = self.projection.as_ref().expect("complete row projection");
        projection.guard_reuse(slot, length, decline, builder, function);
        projection.prepare(self, slot, decline, builder, function)
    }

    pub(super) fn read_projected_row(
        &self,
        slot: I32Local,
        integer: bool,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        self.projection
            .as_ref()
            .expect("complete row projection")
            .read_row(self, slot, integer, builder, function);
    }

    pub(super) fn require_integer_rows(
        &self,
        decline: ControlTarget,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        self.projection
            .as_ref()
            .expect("complete row projection")
            .require_integers(decline, builder, function);
    }

    /// Every row guard captures the complete footprint before a source body and
    /// clears temporary roots before a miss reaches shared prefix publication.
    fn try_prepare_row(
        &self,
        setup: RowSetup,
        slot: I32Local,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> I32Local {
        let s = builder.runtime_schema();
        let accepted = s.reserve_i32_local(function);
        accepted.set_constant(0, function);
        let scratch = RowScratch::new(builder, function);
        let dictionary = match setup {
            RowSetup::Established(RowStorageKind::Inline) => None,
            RowSetup::First | RowSetup::Established(RowStorageKind::Dictionary) => {
                Some(DictionaryScratch::new(builder, function))
            }
        };
        let first = match setup {
            RowSetup::First => Some(FirstRowKeys::new(self, builder, function)),
            RowSetup::Established(_) => None,
        };
        let declined = builder.open_frame(ControlFrameKind::Block, function);
        scratch.load_row(&self.values, slot, builder, function);
        match setup {
            RowSetup::First => {
                scratch.load_row_value(builder, declined, function);
                scratch.load_function_or_ordinary_storage(builder, declined, function);
                let inline_shape = s
                    .reserve_gc_local::<CompactDataShape, Nullable>(function)
                    .initialize(
                        s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                            .read(&scratch.header, s, function)
                            .reference(),
                        function,
                    );
                inline_shape.load(s, function).is_null(function);
                function.instruction(&Instruction::I32Eqz);
                builder.open_frame(ControlFrameKind::If, function);
                self.storage_kind
                    .set_constant(RowStorageKind::Inline as i32, function);
                self.shape.replace(inline_shape.load(s, function), function);
                if let Some(first) = &first {
                    first.resolve(builder, declined, function);
                }
                function.instruction(&Instruction::Else);
                dictionary
                    .as_ref()
                    .expect("first-row dictionary scratch")
                    .capture(&scratch, builder, declined, function);
                if let Some(first) = &first {
                    self.storage_kind
                        .set_constant(RowStorageKind::Dictionary as i32, function);
                    first.resolve_dictionary(
                        &scratch,
                        dictionary.as_ref().expect("first-row dictionary scratch"),
                        builder,
                        declined,
                        function,
                    );
                }
                builder.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                inline_shape.clear(function);
            }
            RowSetup::Established(RowStorageKind::Inline) => {
                scratch.load_inline_row(&self.shape, builder, declined, function);
            }
            RowSetup::Established(RowStorageKind::Dictionary) => {
                scratch.load_row_value(builder, declined, function);
                scratch.load_function_or_ordinary_storage(builder, declined, function);
                dictionary
                    .as_ref()
                    .expect("dictionary-mode scratch")
                    .capture(&scratch, builder, declined, function);
            }
        }
        for ((((path, slot), column), number), name) in self
            .paths
            .iter()
            .zip(&self.slots)
            .zip(&self.columns)
            .zip(&self.numbers)
            .zip(&self.names)
        {
            match setup {
                RowSetup::First => match path {
                    CompactReadPath::ArrayNumber(_, _) => {
                        self.storage_kind.load(function);
                        builder.open_frame(ControlFrameKind::If, function);
                        dictionary
                            .as_ref()
                            .expect("first-row dictionary scratch")
                            .read_slot(&scratch, *slot, name, builder, declined, function);
                        scratch.value.tag().load(function);
                        function.instruction(&Instruction::I32Const(path.tag().tag()));
                        function.instruction(&Instruction::I32Ne);
                        builder.emit_branch_if_to_target(declined, function);
                        function.instruction(&Instruction::Else);
                        scratch.read_inline_slot_eqref(*slot, builder, function);
                        builder.pop_control(ControlFrameKind::If);
                        function.instruction(&Instruction::End);
                        scratch.read_value_ref_array_number(
                            column.expect("ArrayNumber path owns a column local"),
                            *number,
                            builder,
                            declined,
                            function,
                        );
                    }
                    CompactReadPath::StringLength(_) => {
                        self.storage_kind.load(function);
                        builder.open_frame(ControlFrameKind::If, function);
                        dictionary
                            .as_ref()
                            .expect("first-row dictionary scratch")
                            .read_slot(&scratch, *slot, name, builder, declined, function);
                        scratch.value.tag().load(function);
                        function.instruction(&Instruction::I32Const(path.tag().tag()));
                        function.instruction(&Instruction::I32Ne);
                        builder.emit_branch_if_to_target(declined, function);
                        function.instruction(&Instruction::Else);
                        scratch.read_inline_slot_eqref(*slot, builder, function);
                        builder.pop_control(ControlFrameKind::If);
                        function.instruction(&Instruction::End);
                        scratch.read_value_ref_string_length(*number, builder, declined, function);
                    }
                    CompactReadPath::Number(_) | CompactReadPath::CyclicNumber(_) => {
                        self.storage_kind.load(function);
                        builder.open_frame(ControlFrameKind::If, function);
                        dictionary
                            .as_ref()
                            .expect("first-row dictionary scratch")
                            .read_slot(&scratch, *slot, name, builder, declined, function);
                        scratch.read_dictionary_path_number(
                            path, *column, *number, builder, declined, function,
                        );
                        function.instruction(&Instruction::Else);
                        scratch.read_inline_path_number(
                            path, *slot, *column, *number, builder, declined, function,
                        );
                        builder.pop_control(ControlFrameKind::If);
                        function.instruction(&Instruction::End);
                    }
                },
                RowSetup::Established(RowStorageKind::Inline) => {
                    scratch.read_inline_path_number(
                        path, *slot, *column, *number, builder, declined, function,
                    );
                }
                RowSetup::Established(RowStorageKind::Dictionary) => {
                    dictionary
                        .as_ref()
                        .expect("dictionary-mode scratch")
                        .read_slot(&scratch, *slot, name, builder, declined, function);
                    scratch.read_dictionary_path_number(
                        path, *column, *number, builder, declined, function,
                    );
                }
            }
        }
        accepted.set_constant(1, function);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if let Some(first) = first {
            first.release(builder, function);
        }
        if let Some(dictionary) = dictionary {
            dictionary.release(function);
        }
        scratch.release(builder, function);
        accepted
    }

    pub(super) fn publish_row_alias(
        &self,
        iterated: I32Local,
        next_slot: I32Local,
        mask: u32,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let Some(id) = self.row_alias else {
            return;
        };
        let s = builder.runtime_schema();
        iterated.load(function);
        builder.open_frame(ControlFrameKind::If, function);
        // The mirror advances only after a complete source body/update. No
        // admitted operation or guard writes this table or reenters source.
        // Even on a failed next-row guard, the previous slot is unchanged.
        let last = s.reserve_i32_local(function);
        next_slot.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        function.instruction(&Instruction::I32Const(mask as i32));
        function.instruction(&Instruction::I32And);
        last.store(function);
        let slot = s.reserve_eqref_local(function);
        s.array_type::<PackedValueTable>()
            .read(&self.values, last, s, function)
            .store_eq(&slot, function);
        s.release_i32_local(last, function);
        slot.is_null(function);
        builder.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::Unreachable);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        builder.emit_write_local_binding_from_packed_eq(id, &slot, function);
        builder.local_binding(id).mark_initialized(function);
        slot.release(function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    pub(super) fn emit_number(&self, path: CompactPathId, function: &mut Function) {
        self.numbers[path.0].load(function);
    }

    pub(super) fn emit_int32(&self, path: CompactPathId, function: &mut Function) {
        self.int32s[path.0].load(function);
    }

    pub(super) fn clear_roots(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        if let Some(projection) = &self.projection {
            projection.clear_roots(builder, function);
        }
        self.values.set_null(s, function);
        self.shape.set_null(s, function);
        for name in &self.names {
            name.set_null(s, function);
        }
    }

    pub(super) fn release(self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        if let Some(projection) = self.projection {
            projection.release(s, function);
        }
        for value in self.int32s {
            s.release_i32_local(value, function);
        }
        self.values.clear(function);
        self.shape.clear(function);
        s.release_i32_local(self.storage_kind, function);
        for name in self.names {
            name.clear(function);
        }
        for slot in self.slots {
            s.release_i32_local(slot, function);
        }
        for column in self.columns.into_iter().flatten() {
            s.release_i32_local(column, function);
        }
        for number in self.numbers {
            s.release_f64_local(number, function);
        }
    }
}

#[derive(Clone, Copy)]
#[repr(i32)]
pub(super) enum RowStorageKind {
    Inline = 0,
    Dictionary = 1,
}

#[derive(Clone, Copy)]
pub(super) enum RowLoopKind {
    Guarded(RowStorageKind),
    Projected,
}

#[derive(Clone, Copy)]
enum RowSetup {
    First,
    Established(RowStorageKind),
}

/// Construction emits first-row admission before returning this capability.
/// Its bound and next-row guard retain the same borrow and publication target.
pub(super) struct PreparedCompactRows<'a, 'p> {
    rows: &'a CompactPathBorrow<'p>,
    slot: I32Local,
    length: I64Local,
    mask: Option<u32>,
    done: ControlTarget,
}

impl PreparedCompactRows<'_, '_> {
    fn guard_bound(&self, builder: &mut FunctionBuilder<'_>, function: &mut Function) {
        self.slot.load(function);
        self.length.load(function);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(self.done, function);
    }

    fn guard_row(
        &self,
        setup: RowSetup,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let masked = self.mask.map(|mask| {
            let slot = builder.runtime_schema().reserve_i32_local(function);
            self.slot.load(function);
            function.instruction(&Instruction::I32Const(mask as i32));
            function.instruction(&Instruction::I32And);
            slot.store(function);
            slot
        });
        let ready =
            self.rows
                .try_prepare_row(setup, masked.unwrap_or(self.slot), builder, function);
        if let Some(slot) = masked {
            builder.runtime_schema().release_i32_local(slot, function);
        }
        ready.load(function);
        builder.runtime_schema().release_i32_local(ready, function);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(self.done, function);
    }

    pub(super) fn is_projected(&self) -> bool {
        self.rows.projection.is_some()
    }

    pub(super) fn emit_dictionary_mode(&self, function: &mut Function) {
        self.rows.storage_kind.load(function);
    }

    pub(super) fn prepare_next(
        &self,
        kind: RowLoopKind,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        self.guard_bound(builder, function);
        match kind {
            RowLoopKind::Guarded(kind) => {
                self.guard_row(RowSetup::Established(kind), builder, function);
            }
            RowLoopKind::Projected => {
                self.rows
                    .projection
                    .as_ref()
                    .expect("prepared projection owner")
                    .read_row(self.rows, self.slot, false, builder, function);
            }
        }
    }
}

struct FirstRowKeys<'a, 'p> {
    rows: &'a CompactPathBorrow<'p>,
    keys: GcLocal<CompactShapeKeys, Nullable>,
    length: I32Local,
}

impl<'a, 'p> FirstRowKeys<'a, 'p> {
    fn new(
        rows: &'a CompactPathBorrow<'p>,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Self {
        let s = builder.runtime_schema();
        Self {
            rows,
            keys: s.reserve_gc_local(function).initialize_null(s, function),
            length: s.reserve_i32_local(function),
        }
    }

    fn resolve(
        &self,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        self.keys.replace(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&self.rows.shape, s, function)
                .reference()
                .nullable(),
            function,
        );
        s.array_type::<CompactShapeKeys>()
            .length(&self.keys, s, function);
        self.length.store(function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(2));
        function.instruction(&Instruction::I32GtU);
        builder.emit_branch_if_to_target(declined, function);
        for ((path, slot), name) in self
            .rows
            .paths
            .iter()
            .zip(&self.rows.slots)
            .zip(&self.rows.names)
        {
            let Some(key) = path.name() else {
                builder.emit_branch_to_target(declined, function);
                continue;
            };
            let cached = key.cached(builder, function);
            name.replace(cached.load(s, function), function);
            cached.clear(function);
            name.load(s, function).is_null(function);
            builder.emit_branch_if_to_target(declined, function);
            slot.set_constant(0, function);
            let found = builder.open_frame(ControlFrameKind::Block, function);
            let probe = builder.open_frame(ControlFrameKind::Loop, function);
            slot.load(function);
            self.length.load(function);
            function.instruction(&Instruction::I32GeU);
            builder.emit_branch_if_to_target(declined, function);
            let actual = s.reserve_gc_local(function).initialize(
                s.array_type::<CompactShapeKeys>()
                    .read(&self.keys, *slot, s, function)
                    .reference(),
                function,
            );
            let expected = s
                .reserve_gc_local(function)
                .initialize(name.load(s, function).require_non_null(function), function);
            builder.emit_string_payload_equality_i32(&actual, &expected, function);
            expected.clear(function);
            actual.clear(function);
            builder.emit_branch_if_to_target(found, function);
            slot.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            slot.store(function);
            builder.emit_branch_to_target(probe, function);
            builder.pop_control(ControlFrameKind::Loop);
            function.instruction(&Instruction::End);
            builder.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
    }

    fn release(self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        self.keys.clear(function);
        builder
            .runtime_schema()
            .release_i32_local(self.length, function);
    }
}

/// One temporary projection into the existing canonical GC layouts. Its one
/// release is outside every row decline edge and before each source body.
struct RowScratch {
    stored: GcLocal<StoredValue, Nullable>,
    header: GcLocal<OrdinaryObject, Nullable>,
    base: GcLocal<ObjectPropertyStorage, Nullable>,
    array: GcLocal<ArrayObject, Nullable>,
    numbers: GcLocal<NumberBitsI64Array, Nullable>,
    length: I64Local,
    value: ValueLocals,
}

impl RowScratch {
    fn new(builder: &FunctionBuilder<'_>, function: &mut Function) -> Self {
        let s = builder.runtime_schema();
        Self {
            stored: s.reserve_gc_local(function).initialize_null(s, function),
            header: s.reserve_gc_local(function).initialize_null(s, function),
            base: s.reserve_gc_local(function).initialize_null(s, function),
            array: s.reserve_gc_local(function).initialize_null(s, function),
            numbers: s.reserve_gc_local(function).initialize_null(s, function),
            length: s.reserve_i64_local(function),
            value: s.reserve_value_local(function),
        }
    }

    fn load_row(
        &self,
        values: &GcLocal<PackedValueTable, Nullable>,
        slot: I32Local,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        s.array_type::<PackedValueTable>()
            .read(values, slot, s, function)
            .store_eq(self.value.reference(), function);
    }

    fn load_row_value(
        &self,
        builder: &FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        // Dense canonical PackedValues proves this own slot is nonnull; guard
        // defensively before unpacking into the 3-lane value representation.
        self.value
            .reference()
            .non_null_or_branch(builder.local_branch_label(declined), function);
        unpack_eqref_into_value(self.value.reference(), &self.value, s, function);
    }

    fn load_inline_row(
        &self,
        expected_shape: &GcLocal<CompactDataShape, Nullable>,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let miss = builder.local_branch_label(declined);
        let header = self
            .value
            .reference()
            .sealed_reference_or_branch::<OrdinaryObject>(s, miss, function);
        self.header.replace(header.nullable(), function);
        // `expected_shape` is proven non-null on row 0, so a null INLINE_SHAPE
        // (out-of-line storage) never equals it.
        s.field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(&self.header, s, function);
        expected_shape.load(s, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(declined, function);
    }

    fn read_inline_slot_eqref(
        &self,
        slot: I32Local,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        // FirstRowKeys resolves at most two keys. Established rows have the
        // very same shape, so only SLOT0 and SLOT1 can reach this read.
        slot.load(function);
        function.instruction(&Instruction::I32Eqz);
        builder.open_frame(ControlFrameKind::If, function);
        s.field(OrdinaryObjectSchema::SLOT0)
            .read(&self.header, s, function)
            .store_eq(self.value.reference(), function);
        function.instruction(&Instruction::Else);
        s.field(OrdinaryObjectSchema::SLOT1)
            .read(&self.header, s, function)
            .store_eq(self.value.reference(), function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn read_inline_path_number(
        &self,
        path: &CompactReadPath,
        slot: I32Local,
        column: Option<I32Local>,
        number: F64Local,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let miss = builder.local_branch_label(declined);
        self.read_inline_slot_eqref(slot, builder, function);
        match path {
            CompactReadPath::Number(_) | CompactReadPath::CyclicNumber(_) => {
                // Unbox packed i31ref (Smi) or BoxedNumber straight to f64.
                let got = builder.open_frame(ControlFrameKind::Block, function);
                let i31_ty = wasm_encoder::RefType {
                    nullable: false,
                    heap_type: wasm_encoder::HeapType::Abstract {
                        shared: false,
                        ty: wasm_encoder::AbstractHeapType::I31,
                    },
                };
                function.instruction(&Instruction::Block(wasm_encoder::BlockType::Result(
                    wasm_encoder::ValType::Ref(wasm_encoder::RefType::EQREF),
                )));
                self.value.reference().load(function);
                function.instruction(&Instruction::BrOnCastFail {
                    relative_depth: 0,
                    from_ref_type: wasm_encoder::RefType::EQREF,
                    to_ref_type: i31_ty,
                });
                function.instruction(&Instruction::I31GetS);
                function.instruction(&Instruction::F64ConvertI32S);
                number.store(function);
                function.branch_to_label(builder.local_branch_label(got));
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::Drop);
                let boxed = self
                    .value
                    .reference()
                    .cast_or_branch::<BoxedNumber>(s, miss, function);
                s.field(BoxedNumberSchema::BITS).read_top(boxed, function);
                function.instruction(&Instruction::F64ReinterpretI64);
                number.store(function);
                builder.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
            }
            CompactReadPath::StringLength(_) => {
                self.read_value_ref_string_length(number, builder, declined, function);
            }
            CompactReadPath::ArrayNumber(_, _) => {
                self.read_value_ref_array_number(
                    column.expect("ArrayNumber path owns a column local"),
                    number,
                    builder,
                    declined,
                    function,
                );
            }
        }
    }

    fn read_value_ref_string_length(
        &self,
        number: F64Local,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let miss = builder.local_branch_label(declined);
        let string = self
            .value
            .reference()
            .sealed_reference_or_branch::<StringValue>(s, miss, function);
        let units = s
            .field(StringValueSchema::CODE_UNITS)
            .read_top(string, function)
            .reference();
        s.array_type::<CodeUnitArray>().length_top(units, function);
        function.instruction(&Instruction::F64ConvertI32U);
        number.store(function);
    }

    fn read_value_ref_array_number(
        &self,
        column: I32Local,
        number: F64Local,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let miss = builder.local_branch_label(declined);
        let array = self
            .value
            .reference()
            .sealed_reference_or_branch::<ArrayObject>(s, miss, function);
        self.array.replace(array.nullable(), function);
        self.read_packed_array_number(column, number, builder, declined, function);
    }

    fn read_dictionary_path_number(
        &self,
        path: &CompactReadPath,
        column: Option<I32Local>,
        number: F64Local,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        self.value.tag().load(function);
        function.instruction(&Instruction::I32Const(path.tag().tag()));
        function.instruction(&Instruction::I32Ne);
        builder.emit_branch_if_to_target(declined, function);
        if matches!(path, CompactReadPath::StringLength(_)) {
            self.value.reference().load(function);
            function.instruction(&Instruction::RefTestNonNull(
                s.reference_type::<StringValue>(crate::gc_types::GcNullability::NonNullable)
                    .heap_type,
            ));
            function.instruction(&Instruction::I32Eqz);
            builder.emit_branch_if_to_target(declined, function);
            let string = s.reserve_gc_local(function).initialize(
                self.value.cast_reference::<StringValue>(s, function),
                function,
            );
            let units = s.reserve_gc_local(function).initialize(
                s.field(StringValueSchema::CODE_UNITS)
                    .read(&string, s, function)
                    .reference(),
                function,
            );
            s.array_type::<CodeUnitArray>().length(&units, s, function);
            function.instruction(&Instruction::F64ConvertI32U);
            units.clear(function);
            string.clear(function);
            number.store(function);
        } else if let Some(column) = column {
            self.value.reference().load(function);
            function.instruction(&Instruction::RefTestNonNull(
                s.reference_type::<ArrayObject>(crate::gc_types::GcNullability::NonNullable)
                    .heap_type,
            ));
            function.instruction(&Instruction::I32Eqz);
            builder.emit_branch_if_to_target(declined, function);
            self.cast_array(builder, function);
            self.read_packed_array_number(column, number, builder, declined, function);
        } else {
            self.value.scalar().load(function);
            function.instruction(&Instruction::F64ReinterpretI64);
            number.store(function);
        }
    }

    fn read_packed_array_number(
        &self,
        column: I32Local,
        number: F64Local,
        builder: &mut FunctionBuilder<'_>,
        declined: ControlTarget,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        s.field(ArrayObjectSchema::MODE)
            .read(&self.array, s, function);
        function.instruction(&Instruction::I32Const(
            ArrayIndexedStorageMode::PackedNumbers.encode(),
        ));
        function.instruction(&Instruction::I32Ne);
        builder.emit_branch_if_to_target(declined, function);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&self.array, s, function)
            .store_i64(self.length, function);
        self.length.load(function);
        function.instruction(&Instruction::I64Const(1 << 20));
        function.instruction(&Instruction::I64GtU);
        builder.emit_branch_if_to_target(declined, function);
        s.field(ArrayObjectSchema::COUNT)
            .read(&self.array, s, function);
        self.length.load(function);
        function.instruction(&Instruction::I64Ne);
        builder.emit_branch_if_to_target(declined, function);
        column.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        self.length.load(function);
        function.instruction(&Instruction::I64GeU);
        builder.emit_branch_if_to_target(declined, function);
        self.load_numbers(builder, function);
        s.array_type::<NumberBitsI64Array>()
            .length(&self.numbers, s, function);
        function.instruction(&Instruction::I64ExtendI32U);
        self.length.load(function);
        function.instruction(&Instruction::I64LtU);
        builder.emit_branch_if_to_target(declined, function);
        s.array_type::<NumberBitsI64Array>()
            .read(&self.numbers, column, s, function);
        function.instruction(&Instruction::F64ReinterpretI64);
        number.store(function);
    }

    fn cast_array(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        self.array.replace(
            self.value
                .cast_reference::<ArrayObject>(s, function)
                .nullable(),
            function,
        );
    }

    fn load_numbers(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        self.numbers.replace(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&self.array, s, function)
                .reference()
                .nullable(),
            function,
        );
    }

    fn release(self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let s = builder.runtime_schema();
        self.value.clear(function);
        self.numbers.clear(function);
        self.array.clear(function);
        self.base.clear(function);
        self.header.clear(function);
        self.stored.clear(function);
        s.release_i64_local(self.length, function);
    }
}
