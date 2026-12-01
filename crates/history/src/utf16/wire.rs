//! History field JSON for edits measured in UTF-16 units.

use std::{collections::BTreeMap, fmt::Write};

use codemirror_state::{EditError, SerializationError, utf16::SelectionRange};
use serde_json::value::RawValue;

use super::{Branch, ChangeDesc, ChangeSet, EditorSelection, EditorState, Entry, History};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history field");

type Fields<'a> = BTreeMap<String, &'a RawValue>;

impl History {
    /// Encode the Commands 6.11.2 `historyField`, not the editor state.
    /// Branches preserve their exact change and mapping sections, including
    /// inserted line boundaries and isolated surrogates.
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
    /// Restores edit events and their stored selections, not selection-only
    /// commands, effects, or grouping metadata. A change-less entry is
    /// supported only at the base of a branch. Effect-only events with an
    /// empty change set and selections that need normalization are rejected.
    /// Deferred mappings stay lazy.
    pub fn from_json(state: EditorState, json: &str) -> Result<Self, SerializationError> {
        let fields: Fields<'_> = serde_json::from_str(json).map_err(|_| INVALID)?;
        let length = state.text().len();
        let undo = decode_branch(required(&fields, "done")?, length)?;
        let redo = decode_branch(required(&fields, "undone")?, length)?;
        Ok(Self { state, undo, redo })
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
        encode_selection(out, &entry.selection);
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
        encode_selection(out, selection);
    }
    out.push(']');
}

fn encode_selection(out: &mut String, selection: &EditorSelection) {
    out.push_str("{\"ranges\":[");
    for (index, range) in selection.ranges().iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        write!(
            out,
            "{{\"anchor\":{},\"head\":{}}}",
            range.anchor(),
            range.head()
        )
        .unwrap();
    }
    write!(out, "],\"main\":{}}}", selection.main_index()).unwrap();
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
        if changes.is_empty() {
            return Err(INVALID);
        }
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
    let fields = object(value)?;
    let main = count(required(&fields, "main")?)?;
    let ranges = array(required(&fields, "ranges")?)?
        .into_iter()
        .map(|range| {
            let fields = object(range)?;
            let anchor = count(required(&fields, "anchor")?)?;
            let head = count(required(&fields, "head")?)?;
            if anchor.max(head) > length {
                return Err(EditError::InvalidSelection.into());
            }
            Ok(SelectionRange::new(anchor, head))
        })
        .collect::<Result<Vec<_>, SerializationError>>()?;
    let selection = EditorSelection::new(ranges.clone(), main)?;
    if selection.ranges() != ranges || selection.main_index() != main {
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

fn count(value: &RawValue) -> Result<usize, SerializationError> {
    let token = value.get();
    if !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(INVALID);
    }
    token
        .parse()
        .map_err(|_| SerializationError::LengthOverflow)
}
