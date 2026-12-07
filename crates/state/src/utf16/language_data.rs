//! Ordered positional language data for lossless editor states.

use std::{
    any::Any,
    sync::{Arc, LazyLock},
};

use crate::{Assoc, ConfigurationError, LanguageData};

use super::{EditorState, Extension, Facet, StateContext};

/// A positional callback that receives a UTF-16 offset and numeric side.
/// Numeric-side queries can pass offsets past the document end. Check the
/// offset before using it to index the document.
pub type LanguageDataProvider =
    dyn Fn(&StateContext<'_>, usize, f64) -> Vec<Arc<LanguageData>> + Send + Sync;

/// Fixed and computed language data providers in extension precedence order.
/// The output is reused when the same callbacks occur in the same order.
pub static LANGUAGE_DATA: LazyLock<Facet<LanguageDataSource, Vec<LanguageDataSource>>> =
    LazyLock::new(|| Facet::collect_by(LanguageDataSource::same));

pub type NumberLanguageDataProvider =
    dyn Fn(&super::numeric::StateContext<'_>, f64, f64) -> Vec<Arc<LanguageData>> + Send + Sync;

#[derive(Clone)]
pub enum LanguageDataSource {
    Checked(Arc<LanguageDataProvider>),
    Number(Arc<NumberLanguageDataProvider>),
}
impl LanguageDataSource {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Checked(a), Self::Checked(b)) => Arc::ptr_eq(a, b),
            (Self::Number(a), Self::Number(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}
impl From<Arc<LanguageDataProvider>> for LanguageDataSource {
    fn from(p: Arc<LanguageDataProvider>) -> Self {
        Self::Checked(p)
    }
}

/// Register a provider that receives the original Number offset and side, even on checked states.
pub fn language_data_provider_number(
    provider: impl Fn(&super::numeric::StateContext<'_>, f64, f64) -> Vec<Arc<LanguageData>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    LANGUAGE_DATA.of(LanguageDataSource::Number(Arc::new(provider)))
}

fn side_for_assoc(assoc: Assoc) -> f64 {
    match assoc {
        Assoc::Before => -1.0,
        Assoc::After => 1.0,
    }
}

/// Register a language data provider that accepts an association. Numeric-side
/// queries pass the offset unchanged, even past the document end. This provider
/// receives [`Assoc::After`] for a positive side and [`Assoc::Before`] otherwise
/// (including neutral and NaN).
pub fn language_data_provider(
    provider: impl Fn(&StateContext<'_>, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync + 'static,
) -> Extension {
    language_data_provider_with_side(move |state, position, side| {
        let assoc = if side > 0.0 {
            Assoc::After
        } else {
            Assoc::Before
        };
        provider(state, position, assoc)
    })
}

/// Register a [`LanguageDataProvider`] that receives the numeric side unchanged.
/// Both kinds of providers run in extension precedence order and can return
/// multiple records. Each provider defines its own scope.
pub fn language_data_provider_with_side(
    provider: impl Fn(&StateContext<'_>, usize, f64) -> Vec<Arc<LanguageData>> + Send + Sync + 'static,
) -> Extension {
    LANGUAGE_DATA.of(LanguageDataSource::Checked(Arc::new(provider)))
}

fn collect_values<T: Clone>(
    records: Vec<Arc<LanguageData>>,
    get: impl Fn(&LanguageData) -> Option<&T>,
) -> Vec<T> {
    records
        .iter()
        .filter_map(|data| get(data).cloned())
        .collect()
}

impl StateContext<'_> {
    /// Like [`Self::language_data_objects_with_side`], with `Before` as `-1`
    /// and `After` as `1`. An offset past the document end returns no
    /// records and does not call providers.
    pub fn language_data_objects(
        &self,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if position > self.text().len() {
            return Ok(Vec::new());
        }
        self.language_data_objects_with_side(position, side_for_assoc(side))
    }

    /// Return all language data records in provider and record order. Pass
    /// `0.0` for a neutral side or `-1.0` for CodeMirror's default side.
    /// Each provider receives the UTF-16 offset unchanged, even if it is
    /// inside a surrogate pair or past the document end. The `usize` position
    /// cannot represent negative, fractional, or non-finite positions, or
    /// distinguish negative zero from zero. Reads in state-field callbacks
    /// use this context's starting or resulting configuration.
    pub fn language_data_objects_with_side(
        &self,
        position: usize,
        side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        Ok(self
            .facet(&LANGUAGE_DATA)?
            .iter()
            .flat_map(|provider| match provider {
                LanguageDataSource::Checked(f) => f(self, position, side),
                LanguageDataSource::Number(f) => self.with_number(|s| f(s, position as f64, side)),
            })
            .collect())
    }

    /// Return typed values by name. Use the checked offset and side mapping
    /// of [`Self::language_data_objects`].
    pub fn language_data_at<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects(position, side)
            .map(|records| collect_values(records, |data| data.get(name)))
    }

    /// Return values with the requested name and type. Skip absent values
    /// or values of another native type without changing their order. Pass
    /// the offset through as in [`Self::language_data_objects_with_side`].
    pub fn language_data_at_with_side<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects_with_side(position, side)
            .map(|records| collect_values(records, |data| data.get(name)))
    }

    /// Return typed values by exact UTF-16 name. Use the checked offset
    /// and side mapping of [`Self::language_data_objects`].
    pub fn language_data_at_units<T: Any + Clone>(
        &self,
        name: &[u16],
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects(position, side)
            .map(|records| collect_values(records, |data| data.get_units(name)))
    }

    /// Look up a name by exact UTF-16 units, including a lone surrogate. Pass
    /// the offset through as in [`Self::language_data_objects_with_side`].
    pub fn language_data_at_units_with_side<T: Any + Clone>(
        &self,
        name: &[u16],
        position: usize,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects_with_side(position, side)
            .map(|records| collect_values(records, |data| data.get_units(name)))
    }
}

impl super::numeric::StateContext<'_> {
    /// Exact Number query. A checked-only callback requires a representable state and offset.
    pub fn language_data_objects(
        &self,
        position: f64,
        side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        let mut records = Vec::new();
        for provider in self.facet(&LANGUAGE_DATA)?.iter() {
            records.extend(match provider {
                LanguageDataSource::Number(f) => f(self, position, side),
                LanguageDataSource::Checked(f) => {
                    let at = super::numeric::index(position)
                        .map_err(|_| ConfigurationError::InvalidFieldData)?;
                    self.with_checked(|s| Ok(f(s, at, side)))?
                }
            });
        }
        Ok(records)
    }
    pub fn language_data_at<T: Any + Clone>(
        &self,
        name: &str,
        position: f64,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects(position, side)
            .map(|records| collect_values(records, |d| d.get(name)))
    }
    pub fn language_data_at_units<T: Any + Clone>(
        &self,
        name: &[u16],
        position: f64,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.language_data_objects(position, side)
            .map(|records| collect_values(records, |d| d.get_units(name)))
    }
}

impl EditorState {
    pub fn language_data_at_number<T: Any + Clone>(
        &self,
        name: &str,
        position: f64,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.context()
            .with_number(|s| s.language_data_at(name, position, side))
    }
    /// See [`StateContext::language_data_objects`].
    pub fn language_data_objects(
        &self,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        self.context().language_data_objects(position, side)
    }

    /// See [`StateContext::language_data_at`].
    pub fn language_data_at<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.context().language_data_at(name, position, side)
    }

    /// See [`StateContext::language_data_at_units`].
    pub fn language_data_at_units<T: Any + Clone>(
        &self,
        name: &[u16],
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.context().language_data_at_units(name, position, side)
    }

    /// See [`StateContext::language_data_objects_with_side`].
    pub fn language_data_objects_with_side(
        &self,
        position: usize,
        side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        self.context()
            .language_data_objects_with_side(position, side)
    }

    /// See [`StateContext::language_data_at_with_side`].
    pub fn language_data_at_with_side<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.context()
            .language_data_at_with_side(name, position, side)
    }

    /// See [`StateContext::language_data_at_units_with_side`].
    pub fn language_data_at_units_with_side<T: Any + Clone>(
        &self,
        name: &[u16],
        position: usize,
        side: f64,
    ) -> Result<Vec<T>, ConfigurationError> {
        self.context()
            .language_data_at_units_with_side(name, position, side)
    }
}
