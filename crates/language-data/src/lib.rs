//! CodeMirror stock language catalog and shared loaders.

pub mod language_data {
    pub use crate::catalog::{
        CatalogLanguageExt, LANGUAGES, SupportLoad, catalog_code_selection,
        deferred_catalog_code_languages, deferred_catalog_code_languages_for,
    };
    pub use codemirror_languages::language_data::*;
}

mod catalog;
mod parser_info;
use language_data::*;
pub use language_data::*;
