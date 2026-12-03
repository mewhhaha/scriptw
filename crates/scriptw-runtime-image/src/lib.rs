//! Immutable Cargo-produced runtime images, isolated from compiler metadata.
//!
//! Engine admits only checked Cargo outputs before deserializing native code.

pub mod execution;
mod metadata;
pub use metadata::{metadata, portable_metadata};
mod linked_native;
pub use linked_native::{native, portable_native, ExecutableImageRange, LinkedNativeImage};
#[cfg(all(target_os = "linux", any(scriptw_runtime_image, test)))]
mod native_input;
#[cfg(scriptw_shared_intl_pages)]
mod shared_package;

#[cfg(scriptw_runtime_image)]
include!(concat!(env!("OUT_DIR"), "/image_bindings.rs"));

#[inline(never)]
pub fn execution_metadata() -> &'static [u8] {
    #[cfg(scriptw_host_image)]
    return unsafe { &SCRIPTW_RUNTIME_EXECUTION };
    #[cfg(not(scriptw_host_image))]
    &[]
}
#[inline(never)]
pub fn portable_execution_metadata() -> &'static [u8] {
    #[cfg(all(scriptw_runtime_image, not(feature = "native-host-only")))]
    return unsafe { &SCRIPTW_RUNTIME_PORTABLE_EXECUTION };
    #[cfg(not(all(scriptw_runtime_image, not(feature = "native-host-only"))))]
    &[]
}

#[inline(never)]
pub fn intl_metadata() -> &'static [u8] {
    #[cfg(scriptw_runtime_image)]
    // SAFETY: same target-defined immutable array contract as package().
    return unsafe { &SCRIPTW_RUNTIME_INTL_METADATA };
    #[cfg(not(scriptw_runtime_image))]
    &[]
}

#[inline(never)]
pub fn package() -> &'static [u8] {
    #[cfg(scriptw_host_image)]
    // SAFETY: the archive owns this immutable array for the process lifetime.
    return unsafe { SCRIPTW_RUNTIME_PACKAGE.as_slice() };
    #[cfg(not(scriptw_host_image))]
    &[]
}

#[inline(never)]
pub fn manifest_bytes() -> &'static [u8] {
    #[cfg(scriptw_host_image)]
    // SAFETY: same target-defined immutable array contract as package().
    return unsafe { &SCRIPTW_RUNTIME_MANIFEST };
    #[cfg(not(scriptw_host_image))]
    &[]
}

#[inline(never)]
pub fn portable_package() -> &'static [u8] {
    #[cfg(scriptw_shared_intl_pages)]
    return shared_package::portable();
    #[cfg(all(scriptw_portable_package, not(scriptw_shared_intl_pages)))]
    // SAFETY: the target compiler defines this exact immutable array.
    return unsafe { &SCRIPTW_RUNTIME_PORTABLE_PACKAGE };
    #[cfg(not(scriptw_portable_package))]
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

/// Actual length and checksum footer of the checked package omitted from a lean runner.
pub fn portable_package_evidence() -> Option<(u64, [u8; 32])> {
    #[cfg(all(scriptw_runtime_image, not(scriptw_host_image)))]
    return Some(include!(concat!(env!("OUT_DIR"), "/package_framing.rs")));
    #[cfg(not(all(scriptw_runtime_image, not(scriptw_host_image))))]
    None
}

#[cfg(all(test, scriptw_runtime_image))]
mod linked_tests;
