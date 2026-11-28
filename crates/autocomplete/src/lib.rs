//! Headless completion, snippets, and bracket pairs for CodeMirror editors.

use codemirror_state::*;
use codemirror_view::view;

pub mod autocomplete;
pub use autocomplete::*;
