//! History field JSON for edits measured in UTF-16 units.

use std::collections::BTreeMap;

use codemirror_state::{EditError, SerializationError};
use serde_json::value::RawValue;

use super::{Branch, ChangeDesc, ChangeSet, EditorSelection, EditorState, Entry, History};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history field");

type Fields<'a> = BTreeMap<String, &'a RawValue>;

impl History {
    /// Encode the Commands 6.11.2 `historyField`, not the editor state.
    /// Branches preserve their exact change and mapping sections, including
    /// inserted line boundaries and isolated surrogates. This format omits
    /// runtime inverters and effects.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"done\":");
        encode_branch(&mut out, &self.undo);
        out.push_str(",\"undone\":");
        encode_branch(&mut out, &self.redo);
        out.push('}');
        out
    }

    /// Restore the history field for the supplied current state. Use the
    /// same text and line boundaries as when the history was saved. The
    /// field contains no document snapshot; only unit lengths can be checked.
    ///
    /// Restore edit events and selection steps. The grouping clock resets to
    /// zero, and the minimum depth, delay, and join rule use their defaults.
    /// To restore with custom behavior, apply the settings again before the
    /// next update or replay. Deferred mappings stay lazy.
    ///
    /// An entry without a `changes` field is allowed only at a branch base.
    /// A present but empty change set replays as a canceled edit group. The
    /// wire cannot distinguish it from an effect-only event; no effects are
    /// restored. Selections that need normalization are rejected.
    pub fn from_json(state: EditorState, json: &str) -> Result<Self, SerializationError> {
        let fields: Fields<'_> = serde_json::from_str(json).map_err(|_| INVALID)?;
        let length = state.text().len();
        let undo = decode_branch(required(&fields, "done")?, length)?;
        let redo = decode_branch(required(&fields, "undone")?, length)?;
        Ok(Self {
            undo,
            redo,
            ..Self::new(state)
        })
    }
}

fn encode_branch(out: &mut String, branch: &Branch) {
    out.push('[');
    if let Some(selections) = &branch.base_selections {
        out.push_str("{\"selectionsAfter\":");
        encode_selections(out, selections);
        out.push('}');
    }
    for (index, entry) in branch.entries.iter().enumerate() {
        if index != 0 || branch.base_selections.is_some() {
            out.push(',');
        }
        out.push_str("{\"changes\":");
        out.push_str(&entry.changes.to_json());
        if let Some(mapping) = &entry.older_mapping {
            out.push_str(",\"mapped\":");
            out.push_str(&mapping.to_json());
        }
        out.push_str(",\"startSelection\":");
        out.push_str(&entry.selection.to_json());
        out.push_str(",\"selectionsAfter\":");
        encode_selections(out, &entry.selections_after);
        out.push('}');
    }
    out.push(']');
}

fn encode_selections(out: &mut String, selections: &[EditorSelection]) {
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
    for (index, value) in array(value)?.into_iter().enumerate().rev() {
        let fields = object(value)?;
        let selections_after = array(required(&fields, "selectionsAfter")?)?
            .into_iter()
            .map(|value| decode_selection(value, source))
            .collect::<Result<_, _>>()?;
        let Some(changes) = fields.get("changes") else {
            if index != 0 || fields.contains_key("startSelection") || fields.contains_key("mapped")
            {
                return Err(INVALID);
            }
            branch.base_selections = Some(selections_after);
            break;
        };
        let changes = ChangeSet::from_json(changes.get())?;
        if changes.length() != source {
            return Err(EditError::MismatchedLength.into());
        }
        let target = changes.new_length();
        let selection = decode_selection(required(&fields, "startSelection")?, target)?;
        let older_mapping = fields
            .get("mapped")
            .map(|value| ChangeDesc::from_json(value.get()))
            .transpose()?;
        source = if let Some(mapping) = &older_mapping {
            if mapping.new_length() != target {
                return Err(EditError::MismatchedLength.into());
            }
            mapping.length()
        } else {
            target
        };
        branch.entries.push_front(Entry {
            changes,
            effects: Vec::new(),
            selection,
            selections_after,
            older_mapping,
        });
    }
    Ok(branch)
}

fn decode_selection(
    value: &RawValue,
    length: usize,
) -> Result<EditorSelection, SerializationError> {
    let selection = EditorSelection::from_json(value.get()).map_err(|error| match error {
        SerializationError::LengthOverflow => error,
        _ => INVALID,
    })?;
    if selection
        .ranges()
        .iter()
        .any(|range| range.anchor().max(range.head()) > length)
    {
        return Err(EditError::InvalidSelection.into());
    }
    let normalized = EditorSelection::new(selection.ranges().to_vec(), selection.main_index())?;
    if normalized != selection {
        return Err(INVALID);
    }
    Ok(selection)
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
