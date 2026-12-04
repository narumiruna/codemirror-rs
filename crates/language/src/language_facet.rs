use std::sync::Arc;

use codemirror_state::{
    ConfigurationError, EditorState, Extension, Facet, LanguageData, extension::FacetId, utf16,
};

type Entries = Facet<Arc<LanguageData>, Vec<Arc<LanguageData>>>;
type UnitEntries = utf16::Facet<Arc<LanguageData>, Vec<Arc<LanguageData>>>;

/// Typed metadata for a language root. Clones refer to the same installed
/// entries. Two definitions with equal defaults still have distinct identities.
#[derive(Clone)]
pub struct LanguageFacet {
    facet: Arc<Entries>,
    unit_facet: Arc<UnitEntries>,
    base: Option<Arc<LanguageData>>,
}

impl LanguageFacet {
    /// Define a facet with optional defaults after its installed entries.
    pub fn new(base: Option<LanguageData>) -> Self {
        Self::with_utf16_default(base.clone(), base)
    }

    /// Define a distinct facet that uses the supplied default row in both editors.
    /// Facets that share the row still keep their installed entries separate.
    pub fn with_shared_default(base: Arc<LanguageData>) -> Self {
        Self::with_default_rows(Some(base.clone()), Some(base))
    }

    /// Use a different default for the lossless editor. Position-sensitive
    /// values such as bracket tokens can have distinct native types.
    pub fn with_utf16_default(base: Option<LanguageData>, unit_base: Option<LanguageData>) -> Self {
        Self::with_default_rows(base.map(Arc::new), unit_base.map(Arc::new))
    }

    fn with_default_rows(
        base: Option<Arc<LanguageData>>,
        unit_base: Option<Arc<LanguageData>>,
    ) -> Self {
        let defaults = base.clone();
        let facet = Arc::new(Facet::new(move |entries| combine(entries, &defaults)));
        let unit_facet = Arc::new(utf16::Facet::new(move |entries| {
            combine(entries, &unit_base)
        }));
        Self {
            facet,
            unit_facet,
            base,
        }
    }

    /// Install a data entry at the extension's precedence.
    pub fn of(&self, data: LanguageData) -> Extension {
        self.facet.of(Arc::new(data))
    }

    /// Install an entry in a lossless editor at the extension's precedence.
    pub fn of_utf16(&self, data: LanguageData) -> utf16::Extension {
        self.unit_facet.of(Arc::new(data))
    }

    /// Read unit-state entries in precedence order, followed by the default.
    pub fn read_utf16(
        &self,
        state: &utf16::StateContext<'_>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        Ok(state.facet(&self.unit_facet)?.as_ref().clone())
    }

    /// Return the default entry, if set.
    pub fn base(&self) -> Option<&Arc<LanguageData>> {
        self.base.as_ref()
    }

    /// Return the identity shared by this facet and its clones.
    pub fn id(&self) -> FacetId {
        self.facet.id()
    }

    /// Read installed entries in precedence order, followed by the default.
    pub fn read(&self, state: &EditorState) -> Vec<Arc<LanguageData>> {
        state
            .context()
            .facet(&self.facet)
            .expect("typed language data")
            .as_ref()
            .clone()
    }
}

fn combine(
    entries: &[&Arc<LanguageData>],
    base: &Option<Arc<LanguageData>>,
) -> Vec<Arc<LanguageData>> {
    entries
        .iter()
        .copied()
        .chain(base.iter())
        .cloned()
        .collect()
}

impl PartialEq for LanguageFacet {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.facet, &other.facet)
    }
}

impl Eq for LanguageFacet {}

impl From<&LanguageFacet> for FacetId {
    fn from(facet: &LanguageFacet) -> Self {
        facet.id()
    }
}
