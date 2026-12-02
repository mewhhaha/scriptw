//! Export the exact locked Intl data pack ahead of execution.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[path = "src/data_pack/format.rs"]
mod format;
#[path = "src/data_pack/sources.rs"]
mod sources;

#[path = "src/image_build/calendar.rs"]
mod calendar;
#[path = "src/image_build/collator.rs"]
mod collator;
#[path = "src/collator_markers.rs"]
mod collator_markers;
#[path = "src/image_build/export_contract.rs"]
mod export_contract;
#[path = "src/image_build/keyword.rs"]
mod keyword;
#[path = "src/image_build/list.rs"]
mod list;
#[path = "src/image_build/locale.rs"]
mod locale;
#[path = "src/image_build/named_time_zones.rs"]
mod named_time_zones;
#[path = "src/image_build/segmenter.rs"]
mod segmenter;

fn main() {
    println!("cargo:rerun-if-env-changed=SCRIPTW_EXPORT_ASSETS_DIR");
    for source in [
        "build.rs",
        "src/data_pack/format.rs",
        "src/data_pack/sources.rs",
        "src/collator_markers.rs",
        "src/image_build/export_contract.rs",
        "src/image_build/locale.rs",
        "src/image_build/list.rs",
        "src/image_build/collator.rs",
        "src/image_build/segmenter.rs",
        "src/image_build/calendar.rs",
        "src/image_build/keyword.rs",
        "src/image_build/named_time_zones.rs",
        "src/provider/keyword_aliases/generated.rs",
        "data/iana-tzdb-2026a/catalogue.tsv",
        "data/locale-time-zones-iana2026a/zone.tab",
        "data/locale-time-zones-iana2026a/regions.tsv",
        "../../vendor/icu_calendar-2.0.6/src/provider.rs",
        "../../vendor/icu_calendar-2.0.6/src/provider/hijri.rs",
        "../../vendor/icu_calendar-2.0.6/src/cal/hijri/ummalqura_data.rs",
        "src/segmenter/profile.json",
        "Cargo.toml",
        "../../Cargo.lock",
        "../scriptw-intl-collator-data/src/baked.rs",
    ] {
        println!("cargo:rerun-if-changed={source}");
    }
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    for (name, bytes) in [
        (
            "locale-data.blob",
            locale::export().expect("complete pinned ICU Locale data"),
        ),
        (
            "list-data.blob",
            list::export().expect("complete pinned ICU List data"),
        ),
        (
            "collator-data.blob",
            collator::export().expect("complete pinned ICU Collator data"),
        ),
        (
            "segmenter-data.blob",
            segmenter::export().expect("complete pinned ICU Segmenter data"),
        ),
        (
            "calendar-data.blob",
            calendar::export().expect("complete pinned selected calendar data"),
        ),
        (
            "keyword-data.json",
            keyword::export().expect("complete pinned Locale keyword data"),
        ),
        (
            "named-time-zone-data.blob",
            named_time_zones::export().expect("complete pinned IANA transition and country data"),
        ),
    ] {
        fs::write(output.join(name), bytes).expect("write immutable ICU image");
    }
    build_data_pack(&output).expect("build and export pinned Intl data pack");
}

fn build_data_pack(output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use format::{Asset, ENTRY_LEN, HEADER_LEN, MAGIC, MAX_PACK_LEN};
    use sources::{Source, SOURCES};

    let table_end = HEADER_LEN + Asset::COUNT * ENTRY_LEN;
    let mut pack = vec![0; table_end];
    pack[..MAGIC.len()].copy_from_slice(MAGIC);
    pack[MAGIC.len()..HEADER_LEN].copy_from_slice(&u32::try_from(Asset::COUNT)?.to_le_bytes());

    for (index, (asset, source)) in SOURCES.into_iter().enumerate() {
        assert_eq!(asset as usize, index, "SCRWIP01 asset IDs must be in order");
        let path = match source {
            Source::CheckedIn(path) => {
                println!("cargo:rerun-if-changed={path}");
                PathBuf::from(path)
            }
            Source::Generated(name) => output.join(name),
        };
        let raw = fs::read(&path)
            .map_err(|error| format!("read Intl data pack input {}: {error}", path.display()))?;
        let compressed = zstd::bulk::compress(&raw, 19)?;
        let record = [
            asset as u32,
            u32::try_from(pack.len())?,
            u32::try_from(compressed.len())?,
            u32::try_from(raw.len())?,
        ];
        let start = HEADER_LEN + index * ENTRY_LEN;
        let (fields, _) = pack[start..start + ENTRY_LEN].as_chunks_mut::<4>();
        for (field, value) in fields.iter_mut().zip(record) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        pack.extend(compressed);
    }
    assert!(
        pack.len() <= MAX_PACK_LEN,
        "Intl data pack exceeds size limit"
    );
    fs::write(output.join("intl-data.pack"), &pack)?;
    fs::write(output.join("intl-data.sha256"), Sha256::digest(&pack))?;

    if let Some(directory) = std::env::var_os("SCRIPTW_EXPORT_ASSETS_DIR") {
        export_pack(Path::new(&directory), &pack)?;
    }
    Ok(())
}

fn export_pack(directory: &Path, pack: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(directory)?;
    let temp = directory.join(format!(".intl-data.pack.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    let written = file.write_all(pack);
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, directory.join("intl-data.pack")));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
