//! History field JSON for edits measured in UTF-16 units.

use std::{collections::BTreeMap, sync::Arc};

use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeDesc, ChangeSet, EditorSelection, EditorState},
};
use serde_json::value::RawValue;

use super::{
    History,
    installed::require_driver_state,
    journal::{Branch, Edit, Entry, Journal},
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
    /// An entry without a `changes` field is allowed only at a branch base.
    /// A present but empty change set replays as a canceled edit group. The
    /// wire cannot distinguish it from an effect-only event; no effects are
    /// restored. Selections that need normalization are rejected.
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
        out.push_str(&entry.edit.changes.to_json());
        if let Some(mapping) = &entry.edit.older_mapping {
            out.push_str(",\"mapped\":");
            out.push_str(&mapping.to_json());
        }
        out.push_str(",\"startSelection\":");
        out.push_str(&entry.edit.selection.to_json());
        out.push_str(",\"selectionsAfter\":");
        encode_selections(out, entry.selections_after());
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
            branch.base_selections = Some(Arc::new(selections_after));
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
