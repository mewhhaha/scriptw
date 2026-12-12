//! Compile immutable data only, without serializing its initializer into MIR
//! metadata or incremental caches. The ordinary Cargo target compiler defines
//! the exact array ABI; cc's target archiver packages the resulting data object.

#[path = "../../scriptw-engine/src/embedded_runtime/output.rs"]
mod output;

use super::parts::{Alignment, PAGE_ALIGNMENT, PARTS};
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

pub(super) fn declare_cfgs() {
    println!("cargo:rustc-check-cfg=cfg(scriptw_runtime_image)");
    println!("cargo:rustc-check-cfg=cfg(scriptw_shared_intl_pages)");
    println!("cargo:rustc-check-cfg=cfg(scriptw_package_dictionary)");
}

pub(super) fn embed(out: &Path, target: &str) {
    let embedded_package = std::env::var_os("CARGO_FEATURE_EMBEDDED_PACKAGE").is_some();
    let external_native_image = std::env::var_os("CARGO_FEATURE_EXTERNAL_NATIVE_IMAGE").is_some();
    let compressed_images = cfg!(feature = "compressed-images");
    let active_parts: Vec<_> = PARTS
        .into_iter()
        .filter(|(_, _, _, enabled)| *enabled)
        .filter(|(symbol, _, _, _)| {
            embedded_package
                || !matches!(
                    *symbol,
                    "SCRIPTW_RUNTIME_PACKAGE" | "SCRIPTW_RUNTIME_PORTABLE_PACKAGE"
                )
        })
        .filter(|(symbol, _, _, _)| !external_native_image || *symbol != "SCRIPTW_RUNTIME_NATIVE")
        .collect();
    let lengths: Vec<u64> = active_parts
        .iter()
        .map(|(_, name, _, _)| {
            std::fs::metadata(out.join(name))
                .expect("checked runtime producer published every image")
                .len()
        })
        .collect();
    let supported = lengths.iter().any(|&length| length > 0);
    super::selection::configure_bindings(supported);
    if !supported {
        // Unsupported targets retain the ordinary runtime path. They need
        // neither a native data object nor a target archiver for empty images.
        output::write(&out.join("image_bindings.rs"), "")
            .expect("empty image bindings write completely");
        return;
    }
    assert!(lengths.iter().all(|&length| length > 0));
    // Both sides name one layout: the aligned wrapper's first field is the
    // exact image, and its trailing padding is never read as image bytes.
    let align = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => format!("#[repr(C, align({PAGE_ALIGNMENT}))]"),
        Ok("macos") => "#[repr(C, align(16384))]".into(),
        _ => "#[repr(C, align(4096))]".into(),
    };
    let wrapper =
        |v: &str| format!("{align}\n{v}struct PageAligned<const N: usize>({v}[u8; N]);\n");
    let shared = (embedded_package && !compressed_images)
        .then(|| super::shared_package::prepare(out))
        .flatten();
    let mut compressed_meta: Vec<(&'static str, u64, [u8; 32])> = Vec::new();
    let mut prepared_parts: Vec<(&'static str, String, Alignment, u64)> =
        Vec::with_capacity(active_parts.len());
    for ((symbol, name, alignment, _), length) in active_parts.into_iter().zip(lengths) {
        let (name, alignment, length) = match &shared {
            Some(layout) => layout.object_input(symbol, name, alignment, length),
            None => (name, alignment, length),
        };
        #[cfg(feature = "compressed-images")]
        if matches!(symbol, "SCRIPTW_RUNTIME_NATIVE" | "SCRIPTW_RUNTIME_PACKAGE") {
            use sha2::{Digest, Sha256};

            let raw = std::fs::read(out.join(name))
                .expect("checked runtime image exists for compression");
            let digest: [u8; 32] = Sha256::digest(&raw).into();
            // Only a NativeHost compiler that already embeds the pinned Intl
            // pack can share its frames. Native images stay self-contained.
            let dictionary = if symbol == "SCRIPTW_RUNTIME_PACKAGE"
                && cfg!(all(
                    feature = "native-host-only",
                    feature = "intl-package-dictionary",
                    not(feature = "external-intl-data")
                )) {
                println!("cargo:rustc-cfg=scriptw_package_dictionary");
                scriptw_intl::runtime_package_dictionary().expect("checked Intl data pack")
            } else {
                &[]
            };
            let compressed = zstd::bulk::Compressor::with_dictionary(19, dictionary)
                .and_then(|mut compressor| compressor.compress(&raw))
                .expect("zstd-19 compression of runtime image succeeds");
            let zst_name = format!("{name}.zst");
            let zst_len =
                u64::try_from(compressed.len()).expect("compressed image length fits u64");
            output::write(&out.join(&zst_name), &compressed)
                .expect("compressed runtime image writes completely");
            compressed_meta.push((symbol, length, digest));
            prepared_parts.push((symbol, zst_name, Alignment::Byte, zst_len));
            continue;
        }
        prepared_parts.push((symbol, name.to_string(), alignment, length));
    }
    let mut definitions = String::from("#![no_std]\n");
    let mut declarations = String::new();
    if shared.is_some()
        || prepared_parts
            .iter()
            .any(|(_, _, alignment, _)| matches!(alignment, Alignment::Page))
    {
        definitions.push_str(&wrapper("pub "));
        declarations.push_str(&wrapper(""));
    }
    declarations.push_str("unsafe extern \"C\" {\n");
    for (symbol, name, alignment, length) in prepared_parts {
        let path = out.join(name);
        match alignment {
            Alignment::Byte => {
                writeln!(
                    definitions,
                    "#[unsafe(no_mangle)]\npub static {symbol}: [u8; {length}] = *include_bytes!({path:?});"
                )
                .unwrap();
                writeln!(declarations, "    static {symbol}: [u8; {length}];").unwrap();
            }
            Alignment::Page => {
                writeln!(
                    definitions,
                    "#[unsafe(no_mangle)]\npub static {symbol}: PageAligned<{length}> = PageAligned(*include_bytes!({path:?}));"
                )
                .unwrap();
                writeln!(declarations, "    static {symbol}: PageAligned<{length}>;").unwrap();
            }
        }
    }
    declarations.push_str("}\n");
    for (symbol, raw_len, digest) in compressed_meta {
        writeln!(
            declarations,
            "const {symbol}_UNCOMPRESSED_LEN: usize = {raw_len};"
        )
        .unwrap();
        writeln!(
            declarations,
            "#[allow(dead_code)]\nconst {symbol}_UNCOMPRESSED_DIGEST: [u8; 32] = {digest:?};"
        )
        .unwrap();
    }
    if let Some(layout) = shared {
        layout.append_bindings(&mut declarations);
    }
    let source = out.join("image_data.rs");
    let object = out.join("image_data.o");
    output::write(&source, definitions).expect("image data definitions write completely");
    let result = Command::new(std::env::var_os("RUSTC").expect("Cargo target Rust compiler"))
        .args([
            "--edition=2021",
            "--crate-name=scriptw_runtime_image_data",
            "--crate-type=lib",
            "--emit=obj",
            "-Ccodegen-units=1",
            "-Cembed-bitcode=no",
            "-Cdebuginfo=0",
            "-Copt-level=0",
            "-Cpanic=abort",
            "--target",
            target,
        ])
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("Cargo target Rust compiler starts for immutable image data");
    assert!(
        result.status.success(),
        "immutable image data compilation failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    cc::Build::new()
        .object(&object)
        // Cargo propagates the native archive to the final link. Keep another
        // copy out of this leaf's Rust archive and every downstream rebuild.
        .link_lib_modifier("-bundle")
        .compile("scriptw_runtime_images");
    // cc does not register custom objects as watched source inputs. Only the
    // complete archive is consumed downstream; retain no duplicate data object.
    std::fs::remove_file(object).expect("archived image data object is retired");
    output::write(&out.join("image_bindings.rs"), declarations)
        .expect("exact image array declarations write completely");
    println!("cargo:rustc-cfg=scriptw_runtime_image");
}
