//! Bundled CodeMirror grammars and their native editor services.

use codemirror_autocomplete::autocomplete;
use codemirror_commands::commands;
use codemirror_legacy_modes::legacy_modes;
use codemirror_lint::lint;
use codemirror_state::*;
use codemirror_stream_parser::stream_parser;
use codemirror_view::view;

pub mod language;
pub mod language_data;
