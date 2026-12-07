//! Layout sharing must not acquire mutable object state or read-site identity.
const EMIT: &str = include_str!("../../src/emit.rs");
const PROFILE_SITES: &str = include_str!("../../src/emit/profile_sites.rs");
const PLANNING: &str = include_str!("../../src/planning.rs");
const SHAPE: &str = include_str!("../../src/objects/compact_data/shape.rs");
const LITERAL: &str = include_str!("../../src/objects/plain_data_literal.rs");
const READ: &str = include_str!("../../src/objects/property_read_plan.rs");
const CACHE: &str = include_str!("../../src/objects/compact_data/cache.rs");
const HIT: &str = include_str!("../../src/objects/compact_data/cache/hit.rs");
const SITE: &str = include_str!("../../src/objects/compact_data/cache/site.rs");

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    source
        .split_once(start)
        .unwrap_or_else(|| panic!("missing {start}"))
        .1
        .split_once(end)
        .unwrap_or_else(|| panic!("missing {end}"))
        .0
}

fn normalized(source: &str) -> String {
    source.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn literal_layout_identity_is_ordered_keys_and_complete_attributes_only() {
    assert_eq!(
        normalized(between(EMIT, "    CompactShape {", "    },")),
        "names:&'a[&'astr],attributes:crate::heap::DescriptorWord,"
    );
    let registration = between(
        PLANNING,
        "crate::emit::ProgramSiteKind::CompactShape { names, attributes } => {",
        "crate::emit::ProgramSiteKind::OwnDataRecord =>",
    );
    assert!(normalized(registration).contains(concat!(
        "letkey=(names.iter().map(|name|(*name).to_owned()).collect(),",
        "attributes.bits(),);"
    )));
    assert!(registration.contains("if let Some(&site) = shapes.get(&key)"));
    assert!(registration.contains("u32::try_from(shapes.len())"));
    assert!(registration.contains("shapes.insert(key, site)"));

    // One word owns both the interning identity and the immutable GC field.
    let birth = between(
        SHAPE,
        "pub(in crate::objects) fn emit_compact_literal_shape(",
        "pub(crate) fn compile_compact_literal_allocate_helper(",
    );
    assert!(birth.contains("super::transition::default_data_attributes()"));
    assert!(normalized(birth).contains("ProgramSiteKind::CompactShape{names,attributes}"));
    assert!(birth.contains("GcOperand::descriptor_word(attributes)"));
}

#[test]
fn shared_layouts_keep_physical_instance_roots_and_live_object_reads() {
    // A fresh compilation registry cannot alias an unrelated P's numeric IDs.
    assert!(PLANNING.contains("compact_shape_sites: std::cell::RefCell::new(BTreeMap::new())"));
    assert!(SHAPE.contains("ProgramInstanceSchema::COMPACT_SHAPES"));
    assert!(SHAPE.contains("CompactDataShapeResolveArguments::new("));
    assert!(LITERAL.contains("builder.has_source_execution_environment()"));
    assert!(LITERAL.contains("builder.emit_source_literal_prototype_to_value("));
    assert!(LITERAL.contains("CompactLiteralAllocateArguments::new(&prototype, &shape)"));
    assert!(LITERAL.contains("builder.emit_compact_value_store(&object, slot, &value, f)"));

    // Site identity is assigned before placement. Each record lives in
    // its own P global or its own slot in the ProgramInstance table.
    assert!(PLANNING.contains("site_records: std::cell::RefCell::new(Vec::new()),"));
    assert!(EMIT.contains("let position = self.functions.next_site_record(T::KIND)?;"));
    assert!(EMIT.contains("self.runtime_schema().site_record_global(position)"));
    assert!(READ.contains(".next_profiled_site_record(crate::profile::SiteKind::PropertyWrite)"));
    assert!(
        READ.contains("let may_be_ordinary = target.possible_kinds.contains(ValueKind::Object);")
    );
    assert!(READ.contains("self.emit_static_read_site(name, may_be_ordinary, base, value, f)"));
    let profile_site =
        "let site = self.next_profiled_site(crate::profile::SiteKind::PropertyRead)?;";
    let global_site = "let global = self.profiled_site_global(&site)?;";
    assert!(PROFILE_SITES.contains("self.functions.next_profile_site(self.profile_body(), kind)"));
    assert!(PROFILE_SITES.contains("let global = self.next_site_record()?;"));
    let placement = between(SITE, profile_site, global_site);
    assert!(placement.contains("self.functions.suppress_static_read_probe(&site)"));
    assert!(placement.contains("if cold && specialisation.is_none()"));
    assert!(placement.contains(".next_program_site(ProgramSiteKind::OwnDataRecord)?"));
    assert!(normalized(placement).contains(concat!(
        "SharedStaticPropertyReadArguments::new(base,slot,ordinal,",
        "GcIndex::Constant(runtime_key),self.current_environment(),self.current_program(),)"
    )));
    assert!(PLANNING.contains("ProgramSiteKind::OwnDataRecord => &self.next_own_data_read_site"));
    assert!(SITE.contains("self.emit_site_record(global, SiteKey::Literal(name), f)?"));
    assert!(SITE.contains("crate::runtime_helpers::CachedPropertyReadArguments::new("));
    assert!(!READ.contains("OwnDataReadCacheSchema"));

    let shared_read = between(
        CACHE,
        "pub(crate) fn compile_shared_static_property_read_helper(",
        "pub(crate) fn compile_cached_property_read_miss_helper(",
    );
    assert!(shared_read.contains(".own_data_records_covering(p.site, schema, &mut f)"));
    assert!(shared_read.contains("table.read(&records, p.site, schema, &mut f)"));
    assert!(normalized(shared_read).contains("table.write(&records,p.site,"));
    assert!(shared_read.contains("CachedPropertyReadArguments::new("));

    // A cache hit proves the receiver's current storage, shape and key before loading its value.
    // The site reads only the record's cached metadata fields; R fills records.
    assert!(!SITE.contains(".write(record"));
    assert!(SITE.contains("CachedProgramPropertyRecordArguments::new("));
    assert!(SITE.contains("CachedRuntimePropertyRecordArguments::new("));
    assert!(SITE.contains("CachedPropertyRecordArguments::new(&name)"));
    assert!(CACHE.contains(".field(OrdinaryObjectSchema::PROPERTIES)"));
    assert!(HIT.contains(".field(OwnDataReadCacheSchema::SHAPE)"));
    assert!(HIT.contains(".field(OwnDataReadCacheSchema::KEY)"));
    assert!(HIT.contains("self.emit_compact_value_at_object(object, slot, &value, f)"));
    assert!(CACHE.contains("self.emit_cached_compact_read_hit("));
    assert!(HIT.contains("self.emit_cached_compact_identity(key, shape, cache, f)"));
}
