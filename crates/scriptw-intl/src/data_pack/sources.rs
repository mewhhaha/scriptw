//! Build inputs and independent byte-for-byte test fixtures.

use super::format::Asset;

pub(crate) enum Source {
    CheckedIn(&'static str),
    Generated(&'static str),
}

pub(crate) const SOURCES: [(Asset, Source); Asset::COUNT] = [
    (Asset::CalendarBlob, Source::Generated("calendar-data.blob")),
    (Asset::CollatorBlob, Source::Generated("collator-data.blob")),
    (
        Asset::CollatorLocales,
        Source::CheckedIn("data/collator-icu-2/locale-inventory.json"),
    ),
    (
        Asset::DateTimeProfile,
        Source::CheckedIn("src/provider/datetime/generated/profile.json"),
    ),
    (
        Asset::DisplayNames,
        Source::CheckedIn("src/display_names/profile.json"),
    ),
    (
        Asset::Duration,
        Source::CheckedIn("src/duration_format/generated/profile.json"),
    ),
    (Asset::Keywords, Source::Generated("keyword-data.json")),
    (Asset::ListBlob, Source::Generated("list-data.blob")),
    (Asset::LocaleBlob, Source::Generated("locale-data.blob")),
    (
        Asset::LocaleCalendars,
        Source::CheckedIn("data/locale-calendars-cldr-47/profile.json"),
    ),
    (
        Asset::LocaleHourCycles,
        Source::CheckedIn("data/locale-hour-cycles-cldr-47/profile.json"),
    ),
    (
        Asset::LocaleText,
        Source::CheckedIn("data/locale-text-cldr-47/profile.json"),
    ),
    (
        Asset::LocaleWeek,
        Source::CheckedIn("data/locale-week-cldr-47/profile.json"),
    ),
    (
        Asset::NamedTimeZones,
        Source::Generated("named-time-zone-data.blob"),
    ),
    (
        Asset::NumberManifest,
        Source::CheckedIn("data/number-cldr-47/payload-manifest.json"),
    ),
    (
        Asset::NumberProfiles,
        Source::CheckedIn("data/number-cldr-47/profiles.bin"),
    ),
    (
        Asset::RelativeTime,
        Source::CheckedIn("src/relative_time_format/generated/profile.json"),
    ),
    (
        Asset::SegmenterBlob,
        Source::Generated("segmenter-data.blob"),
    ),
    (
        Asset::TimeZoneNames,
        Source::CheckedIn("data/zone-names-cldr-47/native-profile.json"),
    ),
];
