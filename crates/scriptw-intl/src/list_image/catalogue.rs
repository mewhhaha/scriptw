//! Complete pinned List locale catalogue and prefix matching shared by
//! runtime List admission and (when `projection` is enabled) custom projection.

use crate::data_pack::Asset;
use crate::duration_format::DurationProfiles;
use crate::{CanonicalLocaleId, IntlDataImageError, LocaleDataImage};
use icu_list::provider::{ListAndV1, ListOrV1, ListUnitV1};
use icu_provider::prelude::*;
use icu_provider_blob::BlobDataProvider;
use std::collections::BTreeSet;

/// The only constructors derive both domains from the actual full pinned
/// inventory. Consumers cannot supply an arbitrary dependency or public set.
pub(crate) struct ListCatalogue {
    pub(super) public: Box<[CanonicalLocaleId]>,
    pub(super) required: Box<[CanonicalLocaleId]>,
    pub(super) duration: Box<[(CanonicalLocaleId, CanonicalLocaleId)]>,
}

impl ListCatalogue {
    pub(crate) fn full(locale: &LocaleDataImage) -> Result<Self, IntlDataImageError> {
        let image = BlobDataProvider::try_new_from_static_blob(Asset::ListBlob.bytes()?)
            .map_err(IntlDataImageError::consumer)?;
        let canonicalizer = locale.canonicalizer();
        let mut names = BTreeSet::new();
        macro_rules! add_ids {
            ($marker:ty) => {
                let ids = image
                    .iter_ids_for_marker(<$marker>::INFO)
                    .map_err(IntlDataImageError::consumer)?;
                if ids.is_empty() {
                    return Err(IntlDataImageError::consumer(
                        "empty image List marker inventory",
                    ));
                }
                for id in ids {
                    let mut locale: icu_locale::Locale = id
                        .locale
                        .to_string()
                        .parse()
                        .map_err(IntlDataImageError::consumer)?;
                    canonicalizer.canonicalize(&mut locale);
                    names.insert(
                        CanonicalLocaleId::from_data(locale.to_string())
                            .map_err(IntlDataImageError::consumer)?,
                    );
                }
            };
        }
        add_ids!(ListAndV1);
        add_ids!(ListOrV1);
        add_ids!(ListUnitV1);
        names.insert(CanonicalLocaleId::from_data("en-US").map_err(IntlDataImageError::consumer)?);
        let names = names.into_iter().collect::<Vec<_>>().into_boxed_slice();
        let duration = Self::duration_associations_from(&names)?;
        Ok(Self {
            public: names.clone(),
            required: names,
            duration,
        })
    }

    fn duration_associations_from(
        names: &[CanonicalLocaleId],
    ) -> Result<Box<[(CanonicalLocaleId, CanonicalLocaleId)]>, IntlDataImageError> {
        let default = names
            .binary_search_by(|locale| locale.as_str().cmp("en-US"))
            .map_err(IntlDataImageError::consumer)?;
        DurationProfiles::required_list_locales()
            .iter()
            .map(|requested| {
                let index = Self::matching(requested, |candidate| {
                    names
                        .binary_search_by(|locale| locale.as_str().cmp(candidate))
                        .ok()
                })
                .unwrap_or(default);
                Ok((
                    CanonicalLocaleId::from_data(*requested)
                        .map_err(IntlDataImageError::consumer)?,
                    names[index].clone(),
                ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Vec::into_boxed_slice)
    }

    /// The same prefix search owns ordinary resolution and projection dependency
    /// selection. It never substitutes ICU data fallback for public support.
    pub(crate) fn matching(
        requested: &str,
        mut lookup: impl FnMut(&str) -> Option<usize>,
    ) -> Option<usize> {
        let mut candidate = requested;
        loop {
            if let Some(index) = lookup(candidate) {
                return Some(index);
            }
            let position = candidate.rfind('-')?;
            candidate = &candidate[..position];
            if candidate
                .rsplit('-')
                .next()
                .is_some_and(|part| part.len() == 1)
            {
                let position = candidate.rfind('-')?;
                candidate = &candidate[..position];
            }
        }
    }

    pub(crate) fn public_locales(&self) -> &[CanonicalLocaleId] {
        &self.public
    }
    pub(crate) fn required_locales(&self) -> &[CanonicalLocaleId] {
        &self.required
    }
    pub(crate) fn duration_associations(&self) -> &[(CanonicalLocaleId, CanonicalLocaleId)] {
        &self.duration
    }
}
