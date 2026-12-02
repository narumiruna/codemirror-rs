//! Ordered positional language data for lossless editor states.

use std::{
    any::Any,
    sync::{Arc, LazyLock},
};

use crate::{Assoc, ConfigurationError, LanguageData};

use super::{EditorState, Extension, Facet, StateContext};

type Provider = dyn Fn(&StateContext<'_>, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync;
static PROVIDERS: LazyLock<Facet<Arc<Provider>, Vec<Arc<Provider>>>> =
    LazyLock::new(Facet::collect);

/// Register a language data provider. Providers run in extension precedence
/// order and can return multiple records. The caller's association indicates
/// the preferred side of a boundary. The provider defines its own scope.
pub fn language_data_provider(
    provider: impl Fn(&StateContext<'_>, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync + 'static,
) -> Extension {
    PROVIDERS.of(Arc::new(provider))
}

impl StateContext<'_> {
    /// Return all language data records in provider and record order. A unit
    /// offset inside a surrogate pair is valid. An offset past the document
    /// does not call providers. Reads in state-field callbacks use this
    /// context's starting or resulting configuration, not a later snapshot.
    pub fn language_data_objects(
        &self,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if position > self.text().len() {
            return Ok(Vec::new());
        }
        Ok(self
            .facet(&PROVIDERS)?
            .iter()
            .flat_map(|provider| provider(self, position, side))
            .collect())
    }

    /// Return values with the requested name and type. Skip absent values
    /// or values of another native type without changing their order.
    pub fn language_data_at<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        Ok(self
            .language_data_objects(position, side)?
            .iter()
            .filter_map(|data| data.get::<T>(name).cloned())
            .collect())
    }

    /// Look up a name by exact UTF-16 units, including a lone surrogate.
    pub fn language_data_at_units<T: Any + Clone>(
        &self,
        name: &[u16],
        position: usize,
        side: Assoc,
    ) -> Result<Vec<T>, ConfigurationError> {
        Ok(self
            .language_data_objects(position, side)?
            .iter()
            .filter_map(|data| data.get_units::<T>(name).cloned())
            .collect())
    }
}

impl EditorState {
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
}
