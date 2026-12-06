//! Numeric views of the GC schema for host admission and snapshots.

use super::host::{GcHostLayout, GcHostStorage};

/// Execution ABI 125 places 56 static signatures and 7 GC-field signatures
/// before the layouts. The encoder asserts this against its declaration counts.
pub(super) const FIRST_GC_LAYOUT_TYPE_INDEX: u32 = 63;

pub(crate) const fn canonical_foreign_array_type_index(
    value: scriptw_ir::foreign::ForeignValueType,
) -> Option<u32> {
    use scriptw_ir::foreign::ForeignValueType;
    let layout = match value {
        ForeignValueType::Number => return None,
        ForeignValueType::StringUtf16 => GcLayout::CodeUnitArray,
        ForeignValueType::Bytes => GcLayout::ByteArray,
    };
    Some(FIRST_GC_LAYOUT_TYPE_INDEX + layout.ordinal())
}

#[derive(Clone, Copy)]
pub(super) struct ProjectedField {
    owner: GcLayout,
    ordinal: u32,
    storage: Option<GcHostStorage>,
    mutable: bool,
}

impl ProjectedField {
    pub(super) const fn owner(self) -> GcLayout {
        self.owner
    }

    pub(super) const fn ordinal(self) -> u32 {
        self.ordinal
    }

    pub(super) const fn storage(self) -> GcHostStorage {
        match self.storage {
            Some(storage) => storage,
            None => panic!("GC field storage is outside of the host projection"),
        }
    }

    pub(super) const fn mutable(self) -> bool {
        self.mutable
    }
}

macro_rules! host_storage {
    ($nullable:expr; I32Value) => {
        Some(GcHostStorage::I32)
    };
    ($nullable:expr; I64Value) => {
        Some(GcHostStorage::I64)
    };
    ($nullable:expr; I8Value) => {
        Some(GcHostStorage::PackedU8)
    };
    ($nullable:expr; I16Value) => {
        Some(GcHostStorage::PackedU16)
    };
    ($nullable:expr; bool) => {
        Some(GcHostStorage::I32)
    };
    ($nullable:expr; crate::emit::CompletionKind) => {
        Some(GcHostStorage::I32)
    };
    ($nullable:expr; AsyncGeneratorReturnStage) => {
        Some(GcHostStorage::I32)
    };
    ($nullable:expr; AnyGcRef) => {
        Some(GcHostStorage::NullableEqRef)
    };
    ($nullable:expr; GcFunctionRef<$target:ident>) => {
        Some(GcHostStorage::FunctionReference {
            nullable: $nullable,
        })
    };
    ($nullable:expr; GcRef<$target:ident>) => {
        match GcHostLayout::from_gc_layout(GcLayout::$target) {
            Some(layout) => Some(GcHostStorage::Reference {
                layout,
                nullable: $nullable,
            }),
            None => None,
        }
    };
    ($nullable:expr; $($other:tt)+) => {
        None
    };
}

macro_rules! project_gc_layouts {
    ($($kind:ident $owner:ident $(: $parent:ident)? => $schema:ident {
        $($field:ident: $head:ident $(:: $part:ident)* $(< $inner:ident $(:: $item:ident)* >)?, $mutability:ident, $nullability:ident;)*
    })+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum GcLayout { $($owner,)+ }

        impl GcLayout {
            pub(super) const fn ordinal(self) -> u32 {
                self as u32
            }
        }

        // The host consumes only selected fields. Each ordinal still counts
        // all of its owner's declarations, including compiler-private fields.
        $(
            #[allow(dead_code)]
            pub(super) struct $schema;

            #[allow(dead_code)]
            impl $schema {
                pub(super) const FIELD_COUNT: u32 = (&[$(stringify!($field)),*] as &[&str]).len() as u32;
                project_gc_layouts!(@fields $owner 0;
                    $($field: [$head $(:: $part)* $(< $inner $(:: $item)* >)?], $mutability, $nullability;)*
                );
            }
        )+
    };
    (@fields $owner:ident $index:expr;) => {};
    (@fields $owner:ident $index:expr;
        $field:ident: [$($ty:tt)+], $mutability:ident, $nullability:ident; $($rest:tt)*) => {
        pub(super) const $field: ProjectedField = ProjectedField {
            owner: GcLayout::$owner,
            ordinal: $index,
            storage: host_storage!(project_gc_layouts!(@nullable $nullability); $($ty)+),
            mutable: project_gc_layouts!(@mutable $mutability),
        };
        project_gc_layouts!(@fields $owner ($index + 1); $($rest)*);
    };
    (@nullable Nullable) => { true };
    (@nullable NonNullable) => { false };
    (@mutable Mutable) => { true };
    (@mutable Immutable) => { false };
}

with_gc_layout_schema!(project_gc_layouts);
