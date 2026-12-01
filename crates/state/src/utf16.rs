//! Lossless UTF-16 text and headless edits, separate from native byte positions.
//!
//! Use this path when an input can contain lone surrogates or a position can
//! split a surrogate pair. Do not pass its offsets to the UTF-8 byte APIs.
//! This state retains input settings for line breaks and multiple selections.
//! It supports basic transactions, their inverses, and lossless JSON, but does
//! not implement effects, filters, the extension graph, or history.

use crate::{Assoc, EditError};

mod cluster;
mod cursor;
mod input;
mod range_edit;
mod selection;
mod spec;
mod text;
mod wire;

pub use crate::change::utf16_changes::{Change, ChangeDesc, ChangeSet};
pub use cluster::find_cluster_break;
pub use cursor::{Direction, LineCursor, TextCursor};
pub use input::{ChangeSpec, StateConfig, TextInput};
pub use range_edit::{RangeEdit, SelectionEdit};
pub use selection::{EditorSelection, SelectionRange};
pub use spec::{TransactionChanges, TransactionPlan, TransactionSpec};
pub use text::{Line, Text, Units};

/// A lossless document with a selection, measured in UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorState {
    text: Text,
    selection: EditorSelection,
    config: StateConfig,
}

impl EditorState {
    /// Create one headless state. Like an editor without extensions, retain
    /// only the main selection after validating its bounds.
    pub fn new(text: Text, selection: EditorSelection) -> Result<Self, EditError> {
        Self::from_text(text, selection, StateConfig::default())
    }

    /// Create a state and retain `config` for later edits and JSON encoding.
    /// Parse raw units with the configured separator. Preserve the logical
    /// lines of structured text without parsing them again.
    pub fn new_with_config(
        doc: TextInput<'_>,
        selection: EditorSelection,
        config: StateConfig,
    ) -> Result<Self, EditError> {
        Self::from_text(doc.parse(&config)?, selection, config)
    }

    fn from_text(
        text: Text,
        selection: EditorSelection,
        config: StateConfig,
    ) -> Result<Self, EditError> {
        selection.check(text.len())?;
        let selection = if config.allow_multiple_selections() {
            selection
        } else {
            selection.into_single()
        };
        Ok(Self {
            text,
            selection,
            config,
        })
    }

    pub fn config(&self) -> &StateConfig {
        &self.config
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
    /// A `ChangeSet` already contains structured text and is not parsed again.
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
        let state = Self::from_text(text, selection, self.config.clone())?;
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
