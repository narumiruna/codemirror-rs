//! Diagnostics, panels, and tooltips for CodeMirror editors.

use codemirror_state::*;
use codemirror_view::view;

pub mod lint;
pub use lint::*;
