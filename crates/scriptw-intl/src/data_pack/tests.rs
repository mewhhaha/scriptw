use std::{fs, path::Path, process::Command};

use super::sources::{Source, SOURCES};
use super::*;

fn check_original_bytes() {
    for (asset, source) in SOURCES {
        let path = match source {
            Source::CheckedIn(path) => Path::new(env!("CARGO_MANIFEST_DIR")).join(path),
            Source::Generated(path) => Path::new(env!("OUT_DIR")).join(path),
        };
        let expected = fs::read(&path).unwrap();
        let actual = asset.bytes().unwrap();
        assert!(actual == expected, "mismatched bytes for {asset:?}");
        assert!(std::ptr::eq(actual, asset.bytes().unwrap()));
    }
}

#[test]
fn pinned_assets_decode_lazily_and_match_their_sources() {
    // The full unit suite uses the same process-wide pack. Start each route
    // with an empty cache in a fresh test process.
    const WORKER: &str = "SCRIPTW_INTL_TEST_PACK_ROUTE";
    let pack_path = Path::new(env!("OUT_DIR")).join("intl-data.pack");
    let Ok(route) = std::env::var(WORKER) else {
        let routes: &[_] = if cfg!(all(
            feature = "embedded-intl-data",
            not(feature = "external-intl-data")
        )) {
            &["embedded"]
        } else {
            &["environment", "configured"]
        };
        for route in routes {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "data_pack::tests::pinned_assets_decode_lazily_and_match_their_sources",
                ])
                .env(WORKER, route)
                .env("SCRIPTW_INTL_DATA_PATH", &pack_path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{route}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    };
    if route == "configured" {
        configure_data_pack_path(pack_path).unwrap();
    }

    assert!(PACK.get().is_none());
    crate::embedded_date_time_data_image().unwrap();
    let pack = PACK.get().unwrap().as_ref().unwrap();
    let decoded: Vec<_> = SOURCES
        .into_iter()
        .filter_map(|(asset, _)| {
            pack.entries[asset as usize]
                .decoded
                .get()
                .map(|_| asset as u32)
        })
        .collect();
    assert_eq!(
        decoded,
        [
            Asset::CalendarBlob,
            Asset::DateTimeProfile,
            Asset::Keywords,
            Asset::LocaleBlob,
            Asset::NamedTimeZones,
        ]
        .map(|asset| asset as u32)
    );
    check_original_bytes();
}
