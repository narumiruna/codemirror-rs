//! Collaboration and rebasing for CodeMirror editor state.

use codemirror_state::*;

pub mod collab;
pub use collab::*;
mod configuration;
mod pending_history;
pub mod utf16;
