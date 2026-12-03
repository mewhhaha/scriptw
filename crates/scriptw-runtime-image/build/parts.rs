//! The exact inventory of linked immutable data and how each part is aligned.

use super::selection::{NATIVE_HOST, PORTABLE, PORTABLE_PACKAGE};
/// Alignment of the linked symbol.
#[derive(Clone, Copy)]
pub(super) enum Alignment {
    Byte,
    /// A native image Wasmtime maps straight from the executable. 64 KiB is
    /// the largest page size of the supported targets, so the image starts on
    /// a page boundary of the file wherever it is linked.
    Page,
}

pub(super) const PAGE_ALIGNMENT: usize = 64 * 1024;

/// `(symbol, file_name, alignment, enabled)`
pub(super) const PARTS: [(&str, &str, Alignment, bool); 13] = [
    (
        "SCRIPTW_RUNTIME_EXECUTION",
        "scriptw-runtime-execution.bin",
        Alignment::Byte,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_EXECUTION",
        "scriptw-runtime-portable-execution.bin",
        Alignment::Byte,
        PORTABLE,
    ),
    (
        "SCRIPTW_RUNTIME_METADATA",
        "scriptw-runtime-metadata.bin",
        Alignment::Byte,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_METADATA",
        "scriptw-runtime-portable-metadata.bin",
        Alignment::Byte,
        PORTABLE,
    ),
    (
        "SCRIPTW_RUNTIME_INTL_METADATA",
        "scriptw-runtime-intl-metadata.bin",
        Alignment::Byte,
        true,
    ),
    (
        "SCRIPTW_RUNTIME_PACKAGE",
        "scriptw-runtime-package.bin",
        Alignment::Byte,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_NATIVE",
        "scriptw-runtime-native.bin",
        Alignment::Page,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_NATIVE_DIGEST",
        "scriptw-runtime-native.sha256",
        Alignment::Byte,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_MANIFEST",
        "scriptw-runtime-manifest.bin",
        Alignment::Byte,
        NATIVE_HOST,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_PACKAGE",
        "scriptw-runtime-portable-package.bin",
        Alignment::Byte,
        PORTABLE_PACKAGE,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_NATIVE",
        "scriptw-runtime-portable-native.bin",
        Alignment::Page,
        PORTABLE,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_NATIVE_DIGEST",
        "scriptw-runtime-portable-native.sha256",
        Alignment::Byte,
        PORTABLE,
    ),
    (
        "SCRIPTW_RUNTIME_PORTABLE_MANIFEST",
        "scriptw-runtime-portable-manifest.bin",
        Alignment::Byte,
        PORTABLE,
    ),
];
