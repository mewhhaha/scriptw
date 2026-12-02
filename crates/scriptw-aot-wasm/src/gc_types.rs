//! The consumed layout, value, callable and module-global authority for the
//! single Wasm-GC backend. Every function receives the same sealed RuntimeSchema;
//! semantic references remain typed references throughout construction and calls.
//! Private linear memory is limited to numeric wire and transient byte storage.

#[macro_use]
mod schema;
mod host;
mod projection;
mod snapshot;

#[cfg(feature = "compiler")]
include!("gc_types/compiler.rs");

pub use host::*;
pub use snapshot::*;

pub(crate) use projection::canonical_foreign_array_type_index;
#[cfg(feature = "compiler")]
pub(crate) use projection::GcLayout;

/// The sole active ordinary-Array backing. Only the indexed mutation owners
/// publish this mode; logical length never chooses or sizes a representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ArrayIndexedStorageMode {
    DenseDescriptors = 0,
    SparseDescriptors = 1,
    PackedNumbers = 2,
    PackedValues = 3,
}

/// The actual protocol wire domain, including all four execution modes of
/// object/class methods. Allocation and runtime capability checks share it.
macro_rules! function_protocol_codes {
    ($($code:ident => $protocol:expr;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(i32)]
        pub(crate) enum FunctionProtocolCode { $($code,)+ }
        impl FunctionProtocolCode {
            pub(super) const ALL: &'static [Self] = &[$(Self::$code),+];
            pub(crate) const fn encoding(self) -> i32 { self as i32 }
            pub(crate) const fn protocol(self) -> scriptw_ir::FunctionProtocolIr {
                match self { $(Self::$code => $protocol),+ }
            }

        }
    };
}
function_protocol_codes! {
    OrdinaryCallOnly => scriptw_ir::FunctionProtocolIr::OrdinaryCallOnly;
    OrdinaryCallAndConstruct => scriptw_ir::FunctionProtocolIr::OrdinaryCallAndConstruct;
    Arrow => scriptw_ir::FunctionProtocolIr::Arrow;
    Generator => scriptw_ir::FunctionProtocolIr::Generator;
    Async => scriptw_ir::FunctionProtocolIr::Async;
    AsyncArrow => scriptw_ir::FunctionProtocolIr::AsyncArrow;
    AsyncGenerator => scriptw_ir::FunctionProtocolIr::AsyncGenerator;
    ModuleActivation => scriptw_ir::FunctionProtocolIr::ModuleActivation;
    AsyncModuleActivation => scriptw_ir::FunctionProtocolIr::AsyncModuleActivation;
    ObjectOrdinaryMethod => scriptw_ir::FunctionProtocolIr::ObjectMethod(scriptw_ir::FunctionExecutionKind::Ordinary);
    ObjectGeneratorMethod => scriptw_ir::FunctionProtocolIr::ObjectMethod(scriptw_ir::FunctionExecutionKind::Generator);
    ObjectAsyncMethod => scriptw_ir::FunctionProtocolIr::ObjectMethod(scriptw_ir::FunctionExecutionKind::Async);
    ObjectAsyncGeneratorMethod => scriptw_ir::FunctionProtocolIr::ObjectMethod(scriptw_ir::FunctionExecutionKind::AsyncGenerator);
    ObjectGetter => scriptw_ir::FunctionProtocolIr::ObjectGetter;
    ObjectSetter => scriptw_ir::FunctionProtocolIr::ObjectSetter;
    ClassConstructor => scriptw_ir::FunctionProtocolIr::ClassConstructor;
    ClassOrdinaryMethod => scriptw_ir::FunctionProtocolIr::ClassMethod(scriptw_ir::FunctionExecutionKind::Ordinary);
    ClassGeneratorMethod => scriptw_ir::FunctionProtocolIr::ClassMethod(scriptw_ir::FunctionExecutionKind::Generator);
    ClassAsyncMethod => scriptw_ir::FunctionProtocolIr::ClassMethod(scriptw_ir::FunctionExecutionKind::Async);
    ClassAsyncGeneratorMethod => scriptw_ir::FunctionProtocolIr::ClassMethod(scriptw_ir::FunctionExecutionKind::AsyncGenerator);
    ClassGetter => scriptw_ir::FunctionProtocolIr::ClassGetter;
    ClassSetter => scriptw_ir::FunctionProtocolIr::ClassSetter;
}
