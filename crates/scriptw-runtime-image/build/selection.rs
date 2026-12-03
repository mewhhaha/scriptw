//! Cargo unifies features across callers building the same library. A source
//! compiler in that graph requires the complete runtime packages.
#[cfg(all(feature = "native-host-only", feature = "portable-native-only"))]
compile_error!("native-host-only and portable-native-only are mutually exclusive");

pub(crate) const PORTABLE_NATIVE_ONLY: bool = cfg!(all(
    feature = "portable-native-only",
    not(feature = "source-packages")
));

pub(super) const NATIVE_HOST: bool = !PORTABLE_NATIVE_ONLY;
pub(super) const PORTABLE: bool = !cfg!(feature = "native-host-only");
pub(super) const PORTABLE_PACKAGE: bool = NATIVE_HOST && PORTABLE;

pub(super) fn configure_bindings(supported: bool) {
    for (name, available) in [
        ("scriptw_host_image", NATIVE_HOST),
        ("scriptw_portable_package", PORTABLE_PACKAGE),
    ] {
        println!("cargo:rustc-check-cfg=cfg({name})");
        if supported && available {
            println!("cargo:rustc-cfg={name}");
        }
    }
}
