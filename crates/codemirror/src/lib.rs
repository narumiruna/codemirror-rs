//! Native editor types, extensions, language services, and presets.

pub use codemirror_autocomplete::autocomplete;
pub use codemirror_collab::collab;
pub use codemirror_commands::commands;
pub use codemirror_language_data::language_data;
pub use codemirror_languages::language;
pub use codemirror_legacy_modes::legacy_modes;
pub use codemirror_lint::lint;
pub use codemirror_lsp_client::lsp;
pub use codemirror_merge::merge;
pub use codemirror_search::search;
pub mod setup;
pub mod theme_one_dark {
    pub use codemirror_theme_one_dark::theme_one_dark::*;

    /// Resolve the installed styles for a stock language.
    pub fn highlighting_for_native(
        state: &crate::EditorState,
        tags: &[crate::language::HighlightTag],
        language: Option<crate::language_data::NativeLanguage>,
    ) -> crate::language::HighlightProperties {
        highlighting_for_language(
            state,
            tags,
            language.map(|language| language.highlight_id()),
        )
    }
}
pub mod view {
    pub use crate::language_data::viewport::*;
    pub use codemirror_view::view::*;
}

/// Lossless state and editor services in UTF-16 units.
pub mod utf16 {
    pub mod command_keys;
    pub mod setup;

    pub use codemirror_autocomplete::{
        brackets::utf16 as close_brackets, snippet::utf16 as snippet,
    };
    pub use codemirror_collab::utf16 as collab;
    pub use codemirror_commands::utf16 as commands;
    pub use codemirror_history::utf16 as history;
    pub use codemirror_history::utf16::{
        History, HistoryUpdate, UpdateMetadata as HistoryUpdateMetadata,
    };
    pub use codemirror_languages::language::utf16 as language;
    pub use codemirror_search::utf16 as search;
    pub use codemirror_state::utf16::*;
    pub use codemirror_theme_one_dark::theme_one_dark::utf16 as theme_one_dark;
    pub use codemirror_view::view::utf16 as view;
}

pub use codemirror_history::{History, HistoryIsolation, history, inverted_effects};
pub use codemirror_state::*;
pub use codemirror_stream_parser::stream_parser;
