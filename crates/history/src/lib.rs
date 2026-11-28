//! Undo and redo for accepted editor transactions.

use codemirror_state::*;

pub mod history;
pub use codemirror_state::HistoryIsolation;
pub use history::*;
