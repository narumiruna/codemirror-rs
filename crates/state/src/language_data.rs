//! Positional language data from `@codemirror/state` 6.7.6.

use std::{
    any::Any,
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use crate::{Assoc, EditorState, Extension, Facet};

type Value = Arc<dyn Any + Send + Sync>;

/// Named values supplied by a positional provider or a whole-document language.
#[derive(Clone, Default)]
pub struct LanguageData {
    names: HashMap<String, Value>,
    unit_names: HashMap<Vec<u16>, Value>,
}

impl LanguageData {
    /// Set a named value, replacing the previous value for that name.
    pub fn with(self, name: impl Into<String>, value: impl Any + Send + Sync) -> Self {
        self.with_shared(name, Arc::new(value))
    }

    /// Set a name with an existing shared value. Readers of type `T` see
    /// the same allocation, not a value whose type is `Arc<T>`.
    pub fn with_shared<T: Any + Send + Sync>(
        mut self,
        name: impl Into<String>,
        value: Arc<T>,
    ) -> Self {
        self.names.insert(name.into(), value);
        self
    }

    /// Set a name from exact UTF-16 units. If it is valid Unicode, it also
    /// replaces a value with the same Rust string name.
    pub fn with_units(mut self, name: &[u16], value: impl Any + Send + Sync) -> Self {
        if let Ok(name) = String::from_utf16(name) {
            return self.with(name, value);
        }
        self.unit_names.insert(name.to_vec(), Arc::new(value));
        self
    }

    /// Get the value if it exists and has the requested type.
    pub fn get<T: Any>(&self, name: &str) -> Option<&T> {
        self.names.get(name)?.downcast_ref()
    }

    /// Get a typed shared value without cloning its contents.
    pub fn get_shared<T: Any + Send + Sync>(&self, name: &str) -> Option<Arc<T>> {
        self.names.get(name)?.clone().downcast().ok()
    }

    /// Look up an exact UTF-16 name, including unpaired surrogates.
    pub fn get_units<T: Any>(&self, name: &[u16]) -> Option<&T> {
        if let Ok(name) = String::from_utf16(name) {
            return self.get(&name);
        }
        self.unit_names.get(name)?.downcast_ref()
    }
}

/// Comment markers supplied at a document position.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommentTokens<'a> {
    pub line: Option<&'a str>,
    pub block: Option<(&'a str, &'a str)>,
}

type Provider = dyn Fn(&EditorState, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync;

static PROVIDERS: LazyLock<Facet<Arc<Provider>, Vec<Arc<Provider>>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Arc<Provider>]| {
        inputs.iter().map(|provider| Arc::clone(provider)).collect()
    })
});

/// Add a language data provider. Providers run in extension precedence order.
/// Each provider can return data for more than one language, in lookup order.
/// At a shared boundary, `Assoc::Before` prefers the language before the
/// position and `Assoc::After` prefers the language after it. The provider
/// must enforce its own region and boundary rules.
pub fn language_data_provider(
    provider: impl Fn(&EditorState, usize, Assoc) -> Vec<Arc<LanguageData>> + Send + Sync + 'static,
) -> Extension {
    PROVIDERS.of(Arc::new(provider))
}

impl EditorState {
    /// Return every matching value, in provider order. Skip absent values or
    /// values of a different type. An invalid UTF-8 offset calls no providers.
    pub fn language_data_at<T: Any + Clone>(
        &self,
        name: &str,
        position: usize,
        side: Assoc,
    ) -> Vec<T> {
        self.language_data_objects(position, side)
            .into_iter()
            .filter_map(|data| data.get::<T>(name).cloned())
            .collect()
    }

    pub fn language_data_objects(&self, position: usize, side: Assoc) -> Vec<Arc<LanguageData>> {
        if !self.text().is_char_boundary(position) {
            return Vec::new();
        }
        self.context()
            .facet(&PROVIDERS)
            .expect("typed language data providers")
            .iter()
            .flat_map(|provider| provider(self, position, side))
            .collect()
    }
}
