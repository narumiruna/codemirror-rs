//! Editing commands and key bindings.

use codemirror_state::*;
use codemirror_view::view;

mod language {
    pub use codemirror_language::indent_service::{IndentStyle, style as indent_style};
    pub use codemirror_language::*;
    pub use codemirror_state::line_projection;
}

pub mod commands;
pub mod utf16;
pub use commands::*;
