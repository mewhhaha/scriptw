//! Immutable Cargo-produced runtime images, isolated from compiler metadata.
//!
//! Every image comes from the current checked raw runtime producer. Engine
//! independently admits source, target, modes, layout and digests before
//! deserializing native code. The optional external NativeHost image is
//! admitted against the SHA-256 digest embedded in the build.

pub mod execution;
mod metadata;
pub use metadata::{metadata, portable_metadata};
mod linked_native;
#[cfg(feature = "external-native-image")]
pub use linked_native::configure_external_native_path;
pub use linked_native::{
    native, portable_native, try_native, ExecutableImageRange, LinkedNativeImage,
};
#[cfg(all(target_os = "linux", any(scriptw_runtime_image, test)))]
mod native_input;
#[cfg(scriptw_shared_intl_pages)]
mod shared_package;

#[cfg(scriptw_runtime_image)]
include!(concat!(env!("OUT_DIR"), "/image_bindings.rs"));

/// Exact compact receipt of the checked Cargo producer, not caller authority.
#[inline(never)]
pub fn execution_metadata() -> &'static [u8] {
    #[cfg(scriptw_runtime_image)]
    return unsafe { &SCRIPTW_RUNTIME_EXECUTION };
    #[cfg(not(scriptw_runtime_image))]
    &[]
}
#[inline(never)]
pub fn portable_execution_metadata() -> &'static [u8] {
    #[cfg(all(scriptw_runtime_image, not(feature = "native-host-only")))]
    return unsafe { &SCRIPTW_RUNTIME_PORTABLE_EXECUTION };
    #[cfg(not(all(scriptw_runtime_image, not(feature = "native-host-only"))))]
    &[]
}

// The linked archive owns the immutable arrays declared by the generated bindings.
#[inline(never)]
pub fn intl_metadata() -> &'static [u8] {
    #[cfg(scriptw_runtime_image)]
    // SAFETY: same target-defined immutable array contract as package().
    return unsafe { &SCRIPTW_RUNTIME_INTL_METADATA };
    #[cfg(not(scriptw_runtime_image))]
    &[]
}

/// The checked NativeHost compiler package, or an empty slice without
/// the `embedded-package` feature or on an unsupported target.
#[inline(never)]
pub fn package() -> &'static [u8] {
    #[cfg(all(scriptw_runtime_image, feature = "embedded-package"))]
    // SAFETY: the archive owns this immutable array for the process lifetime.
    return unsafe { SCRIPTW_RUNTIME_PACKAGE.as_slice() };
    #[cfg(not(all(scriptw_runtime_image, feature = "embedded-package")))]
    &[]
}

#[inline(never)]
pub fn manifest_bytes() -> &'static [u8] {
    #[cfg(scriptw_runtime_image)]
    // SAFETY: same target-defined immutable array contract as package().
    return unsafe { &SCRIPTW_RUNTIME_MANIFEST };
    #[cfg(not(scriptw_runtime_image))]
    &[]
}

/// The checked Portable compiler package, or an empty slice when omitted.
#[inline(never)]
pub fn portable_package() -> &'static [u8] {
    #[cfg(scriptw_shared_intl_pages)]
    return shared_package::portable();
    #[cfg(all(
        scriptw_runtime_image,
        not(feature = "native-host-only"),
        feature = "embedded-package",
        not(scriptw_shared_intl_pages)
    ))]
    // SAFETY: Cargo's checked producer and target compiler define this exact
    // immutable array in the linked data archive, with no mutable alias.
    return unsafe { &SCRIPTW_RUNTIME_PORTABLE_PACKAGE };
    #[cfg(not(all(
        scriptw_runtime_image,
        not(feature = "native-host-only"),
        feature = "embedded-package"
    )))]
    &[]
}

#[inline(never)]
pub fn portable_manifest_bytes() -> &'static [u8] {
    #[cfg(all(scriptw_runtime_image, not(feature = "native-host-only")))]
    // SAFETY: same target-defined immutable array contract as package().
    return unsafe { &SCRIPTW_RUNTIME_PORTABLE_MANIFEST };
    #[cfg(not(all(scriptw_runtime_image, not(feature = "native-host-only"))))]
    &[]
}

#[cfg(all(test, scriptw_runtime_image))]
mod linked_tests;
