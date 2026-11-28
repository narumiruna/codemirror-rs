//! Language Server Protocol integration for CodeMirror editors.

use codemirror_lint::lint;
use codemirror_state::*;
use codemirror_view::view;

pub mod lsp;
pub use lsp::*;
