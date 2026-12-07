//! History field JSON for edits measured in UTF-16 units.

use std::collections::BTreeMap;

use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeDesc, ChangeSet, EditorSelection, EditorState, numeric},
};
use serde_json::value::RawValue;

use super::{
    History,
    installed::require_driver_state,
    journal::{Branch, Edit, Entry, Journal},
    selection::StoredSelection,
};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history field");

type Fields<'a> = BTreeMap<String, &'a RawValue>;

impl History {
    /// Encode the Commands 6.11.2 `historyField`, not the editor state.
    /// Branches preserve their exact change and mapping sections, including
    /// inserted line boundaries and isolated surrogates. This format omits
    /// the policy, runtime inverters, and effects.
    pub fn to_json(&self) -> String {
        self.journal.to_json()
    }

    /// Restore the history field for the supplied current state. Use the
    /// same text and line boundaries as when the history was saved. The
    /// field contains no document snapshot; only unit lengths can be checked.
    /// For an installed field, use [`super::history_field_json`] instead.
    ///
    /// Restore edit events and selection steps. The grouping clock resets to
    /// zero. The supplied state retains its policy providers for later updates
    /// and replay. If there are no facet inputs, the local settings start at
    /// their defaults; call the setters again to restore custom settings.
    /// Loading does not trim either branch. Deferred mappings stay lazy.
    ///
    /// An entry without changes stores selections but cannot undo an edit.
    /// A present but empty change set replays as a canceled edit group. The
    /// wire cannot distinguish it from an effect-only event; no effects are
    /// restored. Preserve the order of in-bounds selection ranges.
    pub fn from_json(state: EditorState, json: &str) -> Result<Self, SerializationError> {
        require_driver_state(&state).map_err(EditError::from)?;
        let journal = Journal::from_json(state.text().len(), json)?;
        Ok(Self {
            journal,
            ..Self::new(state)
        })
    }
}

impl Journal {
    pub(super) fn to_json(&self) -> String {
        let mut out = String::from("{\"done\":");
        encode_branch(&mut out, self.branch(false));
        out.push_str(",\"undone\":");
        encode_branch(&mut out, self.branch(true));
        out.push('}');
        out
    }

    pub(super) fn from_json(length: usize, json: &str) -> Result<Self, SerializationError> {
        let fields: Fields<'_> = serde_json::from_str(json).map_err(|_| INVALID)?;
        let undo = decode_branch(required(&fields, "done")?, length)?;
        let redo = decode_branch(required(&fields, "undone")?, length)?;
        Ok(Self::from_branches(undo, redo))
    }
}

fn encode_branch(out: &mut String, branch: &Branch) {
    out.push('[');
    for (index, entry) in branch.entries.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push('{');
        if let Some(changes) = &entry.edit.changes {
            out.push_str("\"changes\":");
            out.push_str(&changes.to_json());
            out.push(',');
        }
        if let Some(mapping) = &entry.edit.older_mapping {
            out.push_str("\"mapped\":");
            out.push_str(&mapping.to_json());
            out.push(',');
        }
        if let Some(selection) = &entry.edit.selection {
            out.push_str("\"startSelection\":");
            out.push_str(&selection.to_json());
            out.push(',');
        }
        out.push_str("\"selectionsAfter\":");
        encode_selections(out, entry.selections_after());
        out.push('}');
    }
    out.push(']');
}

fn encode_selections(out: &mut String, selections: &[StoredSelection]) {
    out.push('[');
    for (index, selection) in selections.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push_str(&selection.to_json());
    }
    out.push(']');
}

// Walk each branch from its newest event to its oldest. The deferred map
// runs from the older entries' original space to the result of this event.
// Validate lengths in those stored spaces without reconstructing any text.
fn decode_branch(value: &RawValue, mut source: usize) -> Result<Branch, SerializationError> {
    let mut branch = Branch::default();
    for value in array(value)?.into_iter().rev() {
        let fields = object(value)?;
        let selections_after = array(required(&fields, "selectionsAfter")?)?
            .into_iter()
            .map(|value| decode_selection(value, source))
            .collect::<Result<_, _>>()?;
        let optional = |key: &str| fields.get(key).filter(|v| v.get() != "null");
        let changes = optional("changes")
            .map(|v| ChangeSet::from_json(v.get()))
            .transpose()?;
        if changes.as_ref().is_some_and(|c| c.length() != source) {
            return Err(EditError::MismatchedLength.into());
        }
        let target = changes.as_ref().map_or(source, ChangeSet::new_length);
        let selection = optional("startSelection")
            .map(|v| decode_selection(v, target))
            .transpose()?;
        let older_mapping = optional("mapped")
            .map(|value| ChangeDesc::from_json(value.get()))
            .transpose()?;
        source = if let (Some(_), Some(mapping)) = (&changes, &older_mapping) {
            if mapping.new_length() != target {
                return Err(EditError::MismatchedLength.into());
            }
            mapping.length()
        } else {
            target
        };
        branch.entries.push_front(Entry::new(
            Edit {
                changes,
                effects: Vec::new(),
                selection,
                older_mapping,
            },
            selections_after,
        ));
    }
    Ok(branch)
}

fn decode_selection(
    value: &RawValue,
    length: usize,
) -> Result<StoredSelection, SerializationError> {
    let selection = match EditorSelection::from_json(value.get()) {
        Ok(s) => s,
        Err(error) => {
            let raw =
                numeric::EditorSelection::from_json(value.get()).map_err(|_| match error {
                    SerializationError::LengthOverflow => error,
                    _ => INVALID,
                })?;
            if raw.main().is_none()
                || raw.ranges().iter().any(|r| {
                    r.is_none_or(|r| {
                        !r.from.is_finite() || !r.to.is_finite() || r.to > length as f64
                    })
                })
            {
                return Err(INVALID);
            }
            return Ok(raw.try_into()?);
        }
    };
    if selection
        .ranges()
        .iter()
        .any(|range| range.anchor().max(range.head()) > length)
    {
        return Err(EditError::InvalidSelection.into());
    }
    Ok(StoredSelection::Checked(selection))
}

// Borrow the JSON payload rather than decoding inserted lines into Rust strings.
fn object(value: &RawValue) -> Result<Fields<'_>, SerializationError> {
    serde_json::from_str(value.get()).map_err(|_| INVALID)
}

fn array(value: &RawValue) -> Result<Vec<&RawValue>, SerializationError> {
    serde_json::from_str(value.get()).map_err(|_| INVALID)
}

fn required<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a RawValue, SerializationError> {
    fields.get(key).copied().ok_or(INVALID)
}
