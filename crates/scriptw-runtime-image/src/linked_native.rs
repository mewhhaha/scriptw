//! Native images from the checked Cargo producer and their file backing.
//!
//! The target links immutable bytes directly by default. Their exact address
//! range can be mapped from the kernel's running executable handle on Linux.
//! With `external-native-image`, NativeHost instead verifies the SHA-256
//! digest of a read-only file and retains that same descriptor for mapping.

use std::{fs::File, sync::Arc};

#[cfg(feature = "external-native-image")]
mod external;
#[cfg(feature = "external-native-image")]
pub use external::configure_external_native_path;
#[cfg(all(scriptw_host_image, feature = "compressed-images"))]
mod compressed;

#[cfg(all(
    scriptw_host_image,
    feature = "embedded-package",
    feature = "compressed-images"
))]
pub(crate) use compressed::package as compressed_package;

#[derive(Clone)]
#[cfg_attr(
    not(any(feature = "external-native-image", feature = "compressed-images")),
    derive(Copy)
)]
enum Backing {
    #[cfg_attr(
        any(
            not(scriptw_runtime_image),
            all(
                any(feature = "external-native-image", feature = "compressed-images"),
                feature = "native-host-only"
            )
        ),
        allow(dead_code)
    )]
    Linked(&'static [u8]),
    #[cfg(all(
        scriptw_host_image,
        any(feature = "external-native-image", feature = "compressed-images")
    ))]
    External(ExecutableImageRange),
}

/// One of the checked Cargo-produced native images, together with the digest
/// attested by that build.
#[derive(Clone)]
#[cfg_attr(
    not(any(feature = "external-native-image", feature = "compressed-images")),
    derive(Copy)
)]
pub struct LinkedNativeImage {
    backing: Backing,
    build_digest: &'static [u8; 32],
}

impl LinkedNativeImage {
    /// The linked image through its loaded address, or an empty slice for
    /// an external image. External images are only exposed as file ranges.
    pub fn bytes(&self) -> &'static [u8] {
        match self.backing {
            Backing::Linked(bytes) => bytes,
            #[cfg(all(
                scriptw_host_image,
                any(feature = "external-native-image", feature = "compressed-images")
            ))]
            Backing::External(_) => &[],
        }
    }

    /// The SHA-256 digest attested at build time.
    pub fn build_digest(&self) -> &'static [u8; 32] {
        self.build_digest
    }

    /// The range of the verified external file or of the running executable.
    /// A linked image without a provable file range still has [`Self::bytes`].
    pub fn executable_range(&self) -> Option<ExecutableImageRange> {
        match &self.backing {
            Backing::Linked(bytes) => {
                #[cfg(all(target_os = "linux", any(scriptw_runtime_image, test)))]
                {
                    let (file, offset) = super::native_input::executable_range(bytes)?;
                    Some(ExecutableImageRange {
                        file: Arc::new(file),
                        offset,
                        length: bytes.len(),
                    })
                }
                #[cfg(not(all(target_os = "linux", any(scriptw_runtime_image, test))))]
                {
                    let _ = bytes;
                    None
                }
            }
            #[cfg(all(
                scriptw_host_image,
                any(feature = "external-native-image", feature = "compressed-images")
            ))]
            Backing::External(range) => Some(range.clone()),
        }
    }
}

/// The checked NativeHost image, if it is available and passes verification.
#[inline(never)]
pub fn native() -> Option<LinkedNativeImage> {
    try_native().ok().flatten()
}

/// The checked NativeHost image. An unsupported target has no image, and a
/// missing or mismatched external image returns an error.
#[inline(never)]
pub fn try_native() -> Result<Option<LinkedNativeImage>, String> {
    #[cfg(all(scriptw_host_image, feature = "external-native-image"))]
    return external::native().map(Some);
    #[cfg(all(
        scriptw_host_image,
        feature = "compressed-images",
        not(feature = "external-native-image")
    ))]
    return compressed::native().map(Some);
    #[cfg(all(
        scriptw_host_image,
        not(feature = "external-native-image"),
        not(feature = "compressed-images")
    ))]
    // SAFETY: Cargo's checked producer, its packaging step and the target
    // compiler define these exact immutable statics, with no mutable alias.
    return Ok(Some(unsafe {
        LinkedNativeImage {
            backing: Backing::Linked(&super::SCRIPTW_RUNTIME_NATIVE.0),
            build_digest: &super::SCRIPTW_RUNTIME_NATIVE_DIGEST,
        }
    }));
    #[cfg(not(scriptw_host_image))]
    Ok(None)
}

/// Portable-profile counterpart of [`native`], linked when available.
#[inline(never)]
pub fn portable_native() -> Option<LinkedNativeImage> {
    #[cfg(all(scriptw_runtime_image, not(feature = "native-host-only")))]
    // SAFETY: same target-defined immutable static contract as try_native().
    return Some(unsafe {
        LinkedNativeImage {
            backing: Backing::Linked(&super::SCRIPTW_RUNTIME_PORTABLE_NATIVE.0),
            build_digest: &super::SCRIPTW_RUNTIME_PORTABLE_NATIVE_DIGEST,
        }
    });
    #[cfg(not(all(scriptw_runtime_image, not(feature = "native-host-only"))))]
    None
}

/// An owned, read-only handle to the file supplying an admitted native image.
/// Its range and file identity survive renaming or unlinking that file.
#[derive(Clone)]
pub struct ExecutableImageRange {
    file: Arc<File>,
    offset: u64,
    length: usize,
}

impl ExecutableImageRange {
    /// Another handle to the same open file, for one mapping owner.
    pub fn try_clone_file(&self) -> std::io::Result<File> {
        self.file.try_clone()
    }

    /// Byte offset of the image within the file. The mapper rechecks host
    /// page alignment before mapping.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn length(&self) -> usize {
        self.length
    }
}
