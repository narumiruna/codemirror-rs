//! CodeMirror stock language catalog and shared loaders.

pub mod language_data {
    pub use crate::catalog::{
        CatalogLanguageExt, LANGUAGES, SupportLoad, deferred_catalog_code_languages,
    };
    pub use codemirror_languages::language_data::*;
}

mod catalog;
use language_data::*;
pub use language_data::*;
