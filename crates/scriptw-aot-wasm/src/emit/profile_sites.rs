use super::*;

impl FunctionBuilder<'_> {
    /// The global that holds a new static property site's record, and the
    /// site's reference in the module's site map, minted alike whatever the
    /// profile.
    pub(crate) fn next_profiled_site_record(
        &mut self,
        kind: crate::profile::SiteKind,
    ) -> Result<(crate::gc_types::SiteRecordGlobal, crate::profile::SiteRef), EmitError> {
        let site = self.next_profiled_site(kind)?;
        let global = self.profiled_site_global(&site)?;
        Ok((global, site))
    }

    pub(crate) fn next_profiled_site(
        &self,
        kind: crate::profile::SiteKind,
    ) -> Result<crate::profile::SiteRef, EmitError> {
        self.require_genuine_source_site()?;
        self.functions.next_profile_site(self.profile_body(), kind)
    }

    pub(crate) fn profiled_site_global(
        &mut self,
        site: &crate::profile::SiteRef,
    ) -> Result<crate::gc_types::SiteRecordGlobal, EmitError> {
        let global = self.next_site_record()?;
        self.functions.collect_profile_site(site, global)?;
        Ok(global)
    }

    /// The body of P this builder emits, as a profile names it.
    fn profile_body(&self) -> crate::profile::SiteBody {
        self.function_id.clone().map_or(
            crate::profile::SiteBody::Main,
            crate::profile::SiteBody::Source,
        )
    }

    /// In a Collect-mode P, counts an entry of this body.
    pub(crate) fn emit_profile_body_entry(&self, f: &mut Function) -> Result<(), EmitError> {
        if let Some(counter) = self.functions.profile_body_counter(self.profile_body())? {
            counter.emit_increment(f);
        }
        Ok(())
    }
}
