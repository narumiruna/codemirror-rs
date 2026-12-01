//! Lossless UTF-16 text and headless edits, separate from native byte positions.
//!
//! Use this path when an input can contain lone surrogates or a position can
//! split a surrogate pair. Do not pass its offsets to the UTF-8 byte APIs.
//! This state supports basic transactions, their inverses, and lossless JSON.
//! It does not install extensions or record history.

use crate::{Assoc, EditError};

mod cursor;
mod selection;
mod text;
mod wire;

pub use crate::change::utf16_changes::{Change, ChangeDesc, ChangeSet};
pub use cursor::{Direction, LineCursor, TextCursor};
pub use selection::{EditorSelection, SelectionRange};
pub use text::{Line, Text, Units};

/// A lossless document with a selection, measured in UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorState {
    text: Text,
    selection: EditorSelection,
}

impl EditorState {
    /// Create one headless state. Like an editor without extensions, retain
    /// only the main selection after validating its bounds.
    pub fn new(text: Text, selection: EditorSelection) -> Result<Self, EditError> {
        selection.check(text.len())?;
        Ok(Self {
            text,
            selection: selection.into_single(),
        })
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn selection(&self) -> &EditorSelection {
        &self.selection
    }

    /// Prepare an edit and its inverse without changing this snapshot. An
    /// explicit selection is measured in the new document. Otherwise map
    /// the saved selection through the changes with the default association.
    pub fn update(
        &self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        let text = changes.apply(&self.text)?;
        let selection = match selection {
            Some(selection) => selection,
            None => self.selection.map(changes, Assoc::Before)?,
        };
        let state = Self::new(text, selection)?;
        Ok(Transaction {
            state,
            inverse: changes.invert(&self.text)?,
        })
    }
}

/// A new snapshot and the edit that restores the original text. To restore a
/// previous selection, supply it when applying the inverse.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transaction {
    pub state: EditorState,
    pub inverse: ChangeSet,
}

/// Read at a UTF-16 code unit index. A valid pair returns one supplementary
/// code point. An unpaired surrogate, or a position on a low surrogate,
/// returns that unit's value. An index outside the input returns `None`.
pub fn code_point_at(text: &[u16], index: usize) -> Option<u32> {
    let [first, tail @ ..] = text.get(index..)? else {
        return None;
    };
    match (*first, tail.first().copied()) {
        (lead @ 0xd800..=0xdbff, Some(trail @ 0xdc00..=0xdfff)) => {
            Some(0x10000 + ((u32::from(lead) - 0xd800) << 10) + u32::from(trail) - 0xdc00)
        }
        (unit, _) => Some(u32::from(unit)),
    }
}

/// Return the number of UTF-16 units for a Unicode code point.
pub const fn code_point_size(code: u32) -> usize {
    if code < 0x10000 { 1 } else { 2 }
}

/// Encode one Unicode code point without allocating. This accepts surrogate
/// values and rejects values greater than `0x10ffff`.
pub fn from_code_point(code: u32) -> Option<impl ExactSizeIterator<Item = u16>> {
    let units = match code {
        0..=0xffff => [code as u16, 0],
        0x10000..=0x10ffff => {
            let offset = code - 0x10000;
            [
                0xd800 + (offset >> 10) as u16,
                0xdc00 + (offset & 0x3ff) as u16,
            ]
        }
        _ => return None,
    };
    Some(units.into_iter().take(code_point_size(code)))
}
