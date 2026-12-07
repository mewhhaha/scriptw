//! Complete CLDR47 English timezone-name catalogue with actual IANA ownership.

use crate::data_pack::Asset;
use crate::image::{DataImageComponent, DataImageEnvelope};
use crate::provider::{NamedTimeZones, TimeZoneNames};
use crate::{IntlDataDigest, IntlDataImageError, IntlDataProfile, NamedTimeZoneDataImage};
use std::sync::{Arc, OnceLock};
#[cfg(feature = "projection")]
pub(crate) mod projection;

pub const INTL_TIME_ZONE_NAMES_DATA_CUSTOM_SECTION: &str = "scriptw.intl-time-zone-names-data.v1";
pub(crate) const TIME_ZONE_NAMES_IMAGE_MARKERS: &[&str] = &["scriptw/time-zone/names/cldr47/v1"];

struct AdmittedTimeZoneNamesData {
    envelope: DataImageEnvelope,
    named_digest: IntlDataDigest,
    names: Arc<TimeZoneNames>,
}

/// Exact native names and the selected IANA owner are admitted together.
#[derive(Clone)]
pub struct TimeZoneNamesDataImage(Arc<AdmittedTimeZoneNamesData>);
impl core::fmt::Debug for TimeZoneNamesDataImage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TimeZoneNamesDataImage")
            .field("profile", self.profile())
            .field("digest", &self.digest())
            .finish_non_exhaustive()
    }
}
impl TimeZoneNamesDataImage {
    pub fn for_profile(
        profile: IntlDataProfile,
        named: &NamedTimeZoneDataImage,
    ) -> Result<Self, IntlDataImageError> {
        if let IntlDataProfile::Custom(_id) = &profile {
            if named.named_time_zone_selection().is_some() {
                #[cfg(feature = "projection")]
                {
                    let payload = projection::produce(_id, named)?;
                    return Self::from_bytes(
                        DataImageEnvelope::encode(
                            DataImageComponent::TimeZoneNames,
                            &profile,
                            TIME_ZONE_NAMES_IMAGE_MARKERS,
                            &payload,
                        )?,
                        named,
                    );
                }
                #[cfg(not(feature = "projection"))]
                {
                    return Err(IntlDataImageError::consumer(
                        "projected TimeZoneNames image requires the projection feature",
                    ));
                }
            }
        }
        Self::from_bytes(
            DataImageEnvelope::encode(
                DataImageComponent::TimeZoneNames,
                &profile,
                TIME_ZONE_NAMES_IMAGE_MARKERS,
                Asset::TimeZoneNames.bytes()?,
            )?,
            named,
        )
    }
    pub fn from_bytes(
        bytes: Arc<[u8]>,
        named: &NamedTimeZoneDataImage,
    ) -> Result<Self, IntlDataImageError> {
        let envelope = DataImageEnvelope::decode(
            bytes,
            DataImageComponent::TimeZoneNames,
            TIME_ZONE_NAMES_IMAGE_MARKERS,
        )?;
        if envelope.profile() != named.profile() {
            return Err(IntlDataImageError::consumer(
                "timezone names/IANA profile mismatch",
            ));
        }
        let names = if envelope.blob() == Asset::TimeZoneNames.bytes()? {
            if named.named_time_zone_selection().is_some() {
                return Err(IntlDataImageError::consumer(
                    "unprojected time-zone names paired with selected transition owner",
                ));
            }
            TimeZoneNames::from_json(envelope.blob(), named.zones())
                .map_err(IntlDataImageError::consumer)?
        } else {
            #[cfg(feature = "projection")]
            {
                let catalogue = projection::admit(envelope.blob(), envelope.profile(), named)?;
                TimeZoneNames::from_projection(&catalogue, named.zones())
                    .map_err(IntlDataImageError::consumer)?
            }
            #[cfg(not(feature = "projection"))]
            {
                return Err(IntlDataImageError::consumer(
                    "projected TimeZoneNames image requires the projection feature",
                ));
            }
        };
        let names = Arc::new(names);
        if !names.uses_named_zones(&named.zones()) {
            return Err(IntlDataImageError::consumer(
                "timezone names has a different actual IANA owner",
            ));
        }
        Ok(Self(Arc::new(AdmittedTimeZoneNamesData {
            envelope,
            named_digest: named.digest(),
            names,
        })))
    }
    pub fn bytes(&self) -> Arc<[u8]> {
        self.0.envelope.bytes()
    }
    pub fn digest(&self) -> IntlDataDigest {
        self.0.envelope.digest()
    }
    pub fn profile(&self) -> &IntlDataProfile {
        self.0.envelope.profile()
    }
    pub(crate) fn names(&self) -> Arc<TimeZoneNames> {
        Arc::clone(&self.0.names)
    }
    #[cfg(test)]
    pub(crate) fn names_ref(&self) -> &TimeZoneNames {
        &self.0.names
    }
    pub(crate) fn named_digest(&self) -> IntlDataDigest {
        self.0.named_digest
    }
    pub(crate) fn named_time_zone_selection(&self) -> Option<&[crate::TimeZoneId]> {
        self.0.names.named_time_zone_selection()
    }
    pub(crate) fn uses_named_zones(&self, named: &Arc<NamedTimeZones>) -> bool {
        self.0.names.uses_named_zones(named)
    }
}

pub(crate) fn embedded_time_zone_names_data_image_ref(
) -> Result<&'static TimeZoneNamesDataImage, IntlDataImageError> {
    static IMAGE: OnceLock<Result<TimeZoneNamesDataImage, IntlDataImageError>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let named = crate::embedded_named_time_zone_data_image()?;
            TimeZoneNamesDataImage::for_profile(IntlDataProfile::Minimal, &named)
        })
        .as_ref()
        .map_err(Clone::clone)
}
pub fn embedded_time_zone_names_data_image() -> Result<TimeZoneNamesDataImage, IntlDataImageError> {
    embedded_time_zone_names_data_image_ref().cloned()
}

#[cfg(test)]
mod tests;
