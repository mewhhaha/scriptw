//! SCRWIP01 uses little-endian u32 fields, absolute byte offsets, and one
//! zstd frame per entry. The table and contiguous payloads share ID order.

pub(crate) const MAGIC: &[u8; 8] = b"SCRWIP01";
pub(crate) const HEADER_LEN: usize = MAGIC.len() + 4;
pub(crate) const ENTRY_LEN: usize = 4 * 4;
pub(crate) const MAX_PACK_LEN: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub(crate) enum Asset {
    CalendarBlob,
    CollatorBlob,
    CollatorLocales,
    DateTimeProfile,
    DisplayNames,
    Duration,
    Keywords,
    ListBlob,
    LocaleBlob,
    LocaleCalendars,
    LocaleHourCycles,
    LocaleText,
    LocaleWeek,
    NamedTimeZones,
    NumberManifest,
    NumberProfiles,
    RelativeTime,
    SegmenterBlob,
    TimeZoneNames,
}

impl Asset {
    pub(crate) const COUNT: usize = Self::TimeZoneNames as usize + 1;
}
