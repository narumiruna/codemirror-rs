//! Undo and redo for accepted editor transactions.

use codemirror_state::*;

pub mod history;
pub mod utf16;
pub use codemirror_state::HistoryIsolation;
pub use history::*;
