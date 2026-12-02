//! Search, replace, and match highlighting for CodeMirror editors.

use codemirror_state::*;
use codemirror_view::view;

pub mod search;
pub use search::{utf16, *};
