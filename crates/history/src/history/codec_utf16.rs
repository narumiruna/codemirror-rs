use serde_json::{Value, json};

use crate::{ChangeSet, EditorSelection, EditorState, SerializationError, Text};

use super::{
    History,
    branch::{Branch, Entry},
};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history");
const MAPPED: SerializationError =
    SerializationError::InvalidFormat("UTF-16 history: deferred mappings are not supported");
const RAW_CRLF: SerializationError =
    SerializationError::InvalidFormat("UTF-16 history: raw CRLF line endings are not supported");

impl<M: Clone> History<M> {
    /// Encode only CodeMirror's history field, with UTF-16 coordinates and
    /// explicit line arrays. This is separate from the byte format of [`Self::to_json`].
    ///
    /// Reject deferred mappings and raw CRLF line endings in either branch
    /// or the current text. A CR that is content, not part of an ending, is
    /// supported. Like CodeMirror, this omits runtime effects, host metadata,
    /// group timing, and the native `oppositeSelection` property.
    pub fn to_utf16_json(&self) -> Result<Value, SerializationError> {
        let text = self.state.text();
        check_text(text)?;
        Ok(json!({
            "done": encode(&self.undo, text)?,
            "undone": encode(&self.redo, text)?,
        }))
    }

    /// Restore CodeMirror's UTF-16 history field against the supplied state.
    /// Supply the exact current [`Text`] with its original line boundaries.
    /// For example, use [`Text::from_lines`] with the original line array, or
    /// [`EditorState::from_utf16_json_with_fields`] with the original line
    /// separator when the saved document string is unambiguous.
    ///
    /// Reject deferred mappings, raw CRLF endings, and positions that split
    /// a surrogate pair. Inserted lines must contain valid Unicode scalars.
    /// Use `metadata` for both directions of replay. Replay infers the
    /// opposite selection as CodeMirror does and does not restore effects.
    pub fn from_utf16_json(
        state: EditorState,
        value: &Value,
        metadata: M,
    ) -> Result<Self, SerializationError> {
        let text = state.text();
        check_text(text)?;
        let undo = decode(value.get("done").ok_or(INVALID)?, text, &metadata)?;
        let redo = decode(value.get("undone").ok_or(INVALID)?, text, &metadata)?;
        let mut history = Self::new(state);
        history.undo = undo;
        history.redo = redo;
        Ok(history)
    }
}

fn encode<M>(branch: &Branch<M>, text: &Text) -> Result<Vec<Value>, SerializationError> {
    let mut values = Vec::new();
    let mut source = text.clone();
    for entry in branch.entries.iter().rev() {
        if entry.mapped.is_some() {
            return Err(MAPPED);
        }
        for (_, insert) in entry.changes.text_changes() {
            check_text(insert)?;
        }
        let changes = entry.changes.to_utf16_json(&source)?;
        let selections = encode_selections(&entry.selections_after, &source)?;
        step(&entry.changes, &mut source)?;
        values.push(json!({
            "changes": changes,
            "startSelection": entry.selection.to_utf16_json(&source)?,
            "selectionsAfter": selections,
        }));
    }
    if let Some(selections) = &branch.base_selections {
        values.push(json!({"selectionsAfter": encode_selections(selections, &source)?}));
    }
    values.reverse();
    Ok(values)
}

fn decode<M: Clone>(
    value: &Value,
    text: &Text,
    metadata: &M,
) -> Result<Branch<M>, SerializationError> {
    let mut branch = Branch::default();
    let mut source = text.clone();
    for (index, value) in value.as_array().ok_or(INVALID)?.iter().enumerate().rev() {
        if value.get("mapped").is_some() {
            return Err(MAPPED);
        }
        let selections = value
            .get("selectionsAfter")
            .and_then(Value::as_array)
            .ok_or(INVALID)?
            .iter()
            .map(|selection| EditorSelection::from_utf16_json(selection, &source))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(changes) = value.get("changes") else {
            if index != 0 || value.get("startSelection").is_some() {
                return Err(INVALID);
            }
            branch.base_selections = Some(selections);
            break;
        };
        let changes = ChangeSet::from_utf16_json(changes, &source)?;
        step(&changes, &mut source)?;
        branch.entries.push_front(Entry {
            changes,
            effects: Vec::new(),
            selection: EditorSelection::from_utf16_json(
                value.get("startSelection").ok_or(INVALID)?,
                &source,
            )?,
            opposite_selection: None,
            before: metadata.clone(),
            after: metadata.clone(),
            selections_after: selections,
            mapped: None,
        });
    }
    Ok(branch)
}

fn encode_selections(
    selections: &[EditorSelection],
    text: &Text,
) -> Result<Vec<Value>, SerializationError> {
    selections.iter().map(|s| s.to_utf16_json(text)).collect()
}

// Each branch walks away from the current state. The selectionsAfter use the
// source of the replay change, and the startSelection uses its result.
fn step(changes: &ChangeSet, source: &mut Text) -> Result<(), SerializationError> {
    changes.apply_to(source)?;
    check_text(source)
}

fn check_text(text: &Text) -> Result<(), SerializationError> {
    // Shared change and selection codecs count both raw CRLF bytes. Upstream
    // counts one logical break. A content CR adjacent to LF is not a CRLF ending.
    let mut cursor = text.cursor();
    while let Some(part) = cursor.next() {
        if cursor.line_break() && part == "\r\n" {
            return Err(RAW_CRLF);
        }
    }
    Ok(())
}
