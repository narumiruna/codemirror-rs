use std::{ops::Range, sync::Arc};

use crate::EditError;

use super::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};

const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

/// Input settings shared by a lossless state and its successor states.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StateConfig {
    line_separator: Arc<[u16]>,
    allow_multiple_selections: bool,
}

impl StateConfig {
    /// A nonempty separator is a literal sequence of UTF-16 units. An empty
    /// separator splits raw input on CRLF, CR, and LF, and writes breaks as LF.
    /// If `allow_multiple_selections` is false, keep only the main range.
    pub fn new(line_separator: &[u16], allow_multiple_selections: bool) -> Self {
        Self {
            line_separator: line_separator.into(),
            allow_multiple_selections,
        }
    }

    pub fn line_separator(&self) -> &[u16] {
        &self.line_separator
    }

    pub fn allow_multiple_selections(&self) -> bool {
        self.allow_multiple_selections
    }
}

/// Raw units to split using the state's separator, or text with logical
/// line boundaries already assigned.
#[derive(Clone, Copy, Debug)]
pub enum TextInput<'a> {
    Units(&'a [u16]),
    Text(&'a Text),
}

impl TextInput<'_> {
    pub(super) fn parse(self, config: &StateConfig) -> Result<Text, EditError> {
        match self {
            Self::Units(units) => split_lines(units, config.line_separator()),
            Self::Text(text) => Ok(text.clone()),
        }
    }
}

/// Replace a UTF-16 range with raw units or with structured text. Use empty
/// input for a deletion. Positions refer to the document before the edit.
#[derive(Clone, Debug)]
pub struct ChangeSpec<'a> {
    pub range: Range<usize>,
    pub insert: TextInput<'a>,
}

impl EditorState {
    /// The unit separator used to write a stored break, or LF by default.
    pub fn line_break(&self) -> &[u16] {
        let configured = self.config().line_separator();
        if configured.is_empty() {
            &[LF]
        } else {
            configured
        }
    }

    /// Copy a unit range using this state's output separator. Only stored
    /// breaks are replaced. The range is in the document before rendering.
    pub fn slice_doc(&self, range: Range<usize>) -> Result<Vec<u16>, EditError> {
        self.text().slice_units(range, self.line_break())
    }

    /// Parse raw UTF-16 units as text using this state's separator.
    pub fn to_text(&self, units: &[u16]) -> Result<Text, EditError> {
        TextInput::Units(units).parse(self.config())
    }

    /// Parse each input and bind the changes to this document's length.
    /// All ranges refer to the original document, as in [`ChangeSet::of`].
    pub fn changes(&self, specs: &[ChangeSpec<'_>]) -> Result<ChangeSet, EditError> {
        self.changes_for_len(self.text().len(), specs)
    }

    pub(super) fn changes_for_len(
        &self,
        length: usize,
        specs: &[ChangeSpec<'_>],
    ) -> Result<ChangeSet, EditError> {
        let changes = specs
            .iter()
            .map(|spec| {
                Ok(Change::new(
                    spec.range.clone(),
                    spec.insert.parse(self.config())?,
                ))
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        ChangeSet::of(length, changes)
    }

    /// Parse the changes with this state's settings and apply them through
    /// [`Self::update`]. Pass a selection in the resulting document, or
    /// pass `None` to map the current selection.
    pub fn update_specs(
        &self,
        specs: &[ChangeSpec<'_>],
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        self.update(&self.changes(specs)?, selection)
    }
}

pub(super) fn split_lines(source: &[u16], separator: &[u16]) -> Result<Text, EditError> {
    let mut lines = Vec::new();
    let mut start = 0;
    if separator.is_empty() {
        for (at, &unit) in source.iter().enumerate() {
            if at >= start && matches!(unit, LF | CR) {
                lines.push(&source[start..at]);
                let crlf = unit == CR && source.get(at + 1) == Some(&LF);
                start = at + 1 + usize::from(crlf);
            }
        }
    } else {
        for (at, window) in source.windows(separator.len()).enumerate() {
            if at >= start && window == separator {
                lines.push(&source[start..at]);
                start = at + separator.len();
            }
        }
    }
    lines.push(&source[start..]);
    Text::from_lines(&lines)
}
