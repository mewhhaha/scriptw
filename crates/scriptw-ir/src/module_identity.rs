//! Host-provided module identities and phase-independent request keys.

/// A stable module identity minted by the host's resolution boundary.
///
/// This is deliberately distinct from [`crate::ModuleRequestKeyIr::specifier`]: the
/// latter is source text interpreted relative to a referrer, while this is the
/// normalized key the host resolved that request to. There is no `From<String>`
/// or public field, so request spelling, source text and `import.meta.url`
/// cannot implicitly become graph identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleKey(String);

impl ModuleKey {
    /// Records the stable identity selected by a host resolver.
    ///
    /// This is the only constructor. The host owns normalization because only
    /// it knows whether paths, URLs or an embedder-defined namespace identify
    /// the same module. `scriptw-ir` retains the resulting value but never derives
    /// one from a request specifier.
    #[must_use]
    pub fn from_host(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// The normalized key spelling selected by the host.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Key a one-node graph uses when the caller supplied no filename.
///
/// Not a path, and never resolvable: a caller with no filename also has no
/// directory to resolve relative specifiers against.
pub const ANONYMOUS_MODULE_KEY: &str = "<entry>";

/// One module record at a host locator. Different requested module types at
/// the same locator own distinct records and canonical namespace/default cells.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleRecordKey {
    locator: ModuleKey,
    kind: ModuleKindIr,
}

impl ModuleRecordKey {
    pub fn new(locator: ModuleKey, kind: ModuleKindIr) -> Self {
        Self { locator, kind }
    }
    pub fn locator(&self) -> &ModuleKey {
        &self.locator
    }
    pub const fn kind(&self) -> ModuleKindIr {
        self.kind
    }
}

/// Record syntax is part of host identity and is never inferred from equal bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModuleKindIr {
    SourceText,
    Json,
    Bytes,
    Text,
    ModuleSource,
    Script,
}

impl ModuleKindIr {
    pub const fn code(self) -> u8 {
        match self {
            Self::SourceText => 0,
            Self::Json => 1,
            Self::Script => 2,
            Self::Bytes => 3,
            Self::Text => 4,
            Self::ModuleSource => 5,
        }
    }
    pub fn requested(request: &ModuleRequestKeyIr) -> Self {
        match request.attributes() {
            [attribute] if attribute.key == "type" && attribute.value == "json" => Self::Json,
            [attribute] if attribute.key == "type" && attribute.value == "bytes" => Self::Bytes,
            [attribute] if attribute.key == "type" && attribute.value == "text" => Self::Text,
            _ => Self::SourceText,
        }
    }

    pub fn matches_request(self, request: &ModuleRequestKeyIr) -> bool {
        match self {
            Self::SourceText | Self::ModuleSource => {
                !request.attributes().iter().any(|attribute| {
                    attribute.key == "type"
                        && matches!(attribute.value.as_str(), "json" | "bytes" | "text")
                })
            }
            Self::Json => matches!(request.attributes(), [attribute]
                if attribute.key == "type" && attribute.value == "json"),
            Self::Bytes => matches!(request.attributes(), [attribute]
                if attribute.key == "type" && attribute.value == "bytes"),
            Self::Text => matches!(request.attributes(), [attribute]
                if attribute.key == "type" && attribute.value == "text"),
            Self::Script => false,
        }
    }
}

/// One `with { key: value }` import attribute.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImportAttributeIr {
    /// Attribute key, as written.
    pub key: String,
    /// Attribute value, as written.
    pub value: String,
}

/// A repeated key refused by [`ModuleRequestAttributesIr`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateImportAttributeKeyIr {
    key: String,
}

impl DuplicateImportAttributeKeyIr {
    /// The duplicated attribute key.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl core::fmt::Display for DuplicateImportAttributeKeyIr {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "duplicate import attribute key: {}", self.key)
    }
}

impl std::error::Error for DuplicateImportAttributeKeyIr {}

/// The canonical `[[Attributes]]` list of a ModuleRequest Record.
///
/// Keys are unique and sorted by UTF-16 code-unit order. The storage is
/// private and only an immutable slice escapes, so derived request identity
/// cannot drift after a request becomes a graph-map key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ModuleRequestAttributesIr(Vec<ImportAttributeIr>);

impl ModuleRequestAttributesIr {
    /// Validates and canonicalizes one import-attribute list.
    ///
    /// # Errors
    /// Returns the duplicated key when the input contains two records with the
    /// same key. Static import syntax rejects that shape, and dynamic import
    /// obtains keys from an object's unique own-property keys.
    pub fn try_new(
        attributes: impl IntoIterator<Item = ImportAttributeIr>,
    ) -> Result<Self, DuplicateImportAttributeKeyIr> {
        let mut attributes: Vec<_> = attributes.into_iter().collect();
        attributes.sort_by(|left, right| left.key.encode_utf16().cmp(right.key.encode_utf16()));
        if let Some(pair) = attributes
            .windows(2)
            .find(|pair| pair[0].key == pair[1].key)
        {
            return Err(DuplicateImportAttributeKeyIr {
                key: pair[0].key.clone(),
            });
        }
        Ok(Self(attributes))
    }

    /// The empty attribute list.
    #[must_use]
    pub const fn empty() -> Self {
        Self(Vec::new())
    }

    /// Canonical attributes in UTF-16 key order.
    #[must_use]
    pub fn as_slice(&self) -> &[ImportAttributeIr] {
        &self.0
    }
}

/// The phase-free identity of a `ModuleRequest` Record.
///
/// `ModuleRequestsEqual` compares only `[[Specifier]]` and `[[Attributes]]`.
/// Keeping both fields private makes the canonical form immutable after this
/// value becomes a host-resolution or module-map key.
///
/// ```compile_fail
/// use scriptw_ir::{ModuleRequestAttributesIr, ModuleRequestKeyIr};
///
/// let _ = ModuleRequestKeyIr {
///     specifier: "./m.js".to_string(),
///     attributes: ModuleRequestAttributesIr::empty(),
/// };
/// ```
///
/// ```compile_fail
/// use scriptw_ir::ModuleRequestKeyIr;
///
/// let mut request = ModuleRequestKeyIr::plain("./m.js");
/// request.specifier = "./other.js".to_string();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleRequestKeyIr {
    /// `[[Specifier]]`, exactly as written.
    specifier: String,
    /// `[[Attributes]]`, sorted by key.
    attributes: ModuleRequestAttributesIr,
}

impl ModuleRequestKeyIr {
    /// Creates a key from an already canonical attribute list.
    #[must_use]
    pub fn new(specifier: impl Into<String>, attributes: ModuleRequestAttributesIr) -> Self {
        Self {
            specifier: specifier.into(),
            attributes,
        }
    }

    /// Validates raw attributes and creates their key in one operation.
    ///
    /// # Errors
    /// Returns the duplicated key when `attributes` contains one.
    pub fn try_new(
        specifier: impl Into<String>,
        attributes: impl IntoIterator<Item = ImportAttributeIr>,
    ) -> Result<Self, DuplicateImportAttributeKeyIr> {
        Ok(Self::new(
            specifier,
            ModuleRequestAttributesIr::try_new(attributes)?,
        ))
    }

    /// A request key with no attributes.
    #[must_use]
    pub fn plain(specifier: impl Into<String>) -> Self {
        Self::new(specifier, ModuleRequestAttributesIr::empty())
    }

    /// `[[Specifier]]`, exactly as written.
    #[must_use]
    pub fn specifier(&self) -> &str {
        &self.specifier
    }

    /// Canonical `[[Attributes]]` in UTF-16 key order.
    #[must_use]
    pub fn attributes(&self) -> &[ImportAttributeIr] {
        self.attributes.as_slice()
    }
}
