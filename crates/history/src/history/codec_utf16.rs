use std::ops::Range;

use serde_json::{Value, json};

use crate::{
    ChangeDesc, EditError, EditorSelection, EditorState, LogicalUtf16, SerializationError, Text,
};

use super::{
    History,
    branch::{Branch, Entry},
};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history");
const MAPPED_IMPORT: SerializationError =
    SerializationError::InvalidFormat("UTF-16 history: deferred mappings are not supported");

impl<M: Clone> History<M> {
    /// Encode only CodeMirror's history field, with UTF-16 coordinates and
    /// explicit line arrays. This is separate from the byte format of [`Self::to_json`].
    ///
    /// Count each recorded CRLF ending as one unit. Keep CR and LF that are
    /// line content. Export runtime deferred mappings, but reject byte-only
    /// mappings restored by [`Self::from_json`]. Reject any section or stored
    /// selection endpoint that splits a raw ending, including edits that
    /// create a raw CRLF across a section boundary. Like CodeMirror,
    /// this omits runtime effects, host metadata, group timing, and the
    /// native `oppositeSelection` property.
    pub fn to_utf16_json(&self) -> Result<Value, SerializationError> {
        let text = self.state.text();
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
    /// Preserve unchanged bytes and use LF for breaks stored in the history
    /// field. Reject deferred mappings, changes that join bytes into a raw
    /// CRLF across a section boundary, and positions that split a surrogate
    /// pair. Inserted lines must contain valid Unicode scalars.
    /// Use `metadata` for both directions of replay. Replay infers the
    /// opposite selection as CodeMirror does and does not restore effects.
    pub fn from_utf16_json(
        state: EditorState,
        value: &Value,
        metadata: M,
    ) -> Result<Self, SerializationError> {
        let text = state.text();
        let undo = decode(value.get("done").ok_or(INVALID)?, text, &metadata)?;
        let redo = decode(value.get("undone").ok_or(INVALID)?, text, &metadata)?;
        let mut history = Self::new(state);
        history.undo = undo;
        history.redo = redo;
        Ok(history)
    }
}

// Each branch walks away from the current state. The selectionsAfter use the
// source of the replay change, and the startSelection uses its result.
fn encode<M>(branch: &Branch<M>, text: &Text) -> Result<Vec<Value>, SerializationError> {
    let mut values = Vec::new();
    let mut source = text.clone();
    for entry in branch.entries.iter().rev() {
        let (changes, target) = LogicalUtf16(&source).encode_changes(&entry.changes)?;
        let mut value = json!({
            "changes": changes,
            "startSelection": LogicalUtf16(&target).encode_selection(&entry.selection)?,
            "selectionsAfter": encode_selections(&entry.selections_after, &source)?,
        });
        source = if let Some(mapping) = &entry.mapped {
            let older = mapping.source(&target)?;
            value["mapped"] = encode_mapping(&mapping.desc, &older, &target)?;
            older
        } else {
            target
        };
        values.push(value);
    }
    if let Some(selections) = &branch.base_selections {
        values.push(json!({"selectionsAfter": encode_selections(selections, &source)?}));
    }
    values.reverse();
    Ok(values)
}

fn encode_mapping(
    mapping: &ChangeDesc,
    before: &Text,
    after: &Text,
) -> Result<Value, SerializationError> {
    let mut parts = Vec::new();
    let mut gaps = mapping.gaps().peekable();
    let push_gap = |parts: &mut Vec<Value>, old, new| -> Result<(), SerializationError> {
        let width = logical_width(before, old)?;
        if width != logical_width(after, new)? {
            return Err(EditError::InvalidRange.into());
        }
        parts.extend([Value::from(width), Value::from(-1)]);
        Ok(())
    };
    for (old, new) in mapping.changed_ranges() {
        while let Some((a, b)) = gaps.next_if(|(a, _)| a.end <= old.start) {
            push_gap(&mut parts, a, b)?;
        }
        parts.extend([
            Value::from(logical_width(before, old)?),
            Value::from(logical_width(after, new)?),
        ]);
    }
    for (old, new) in gaps {
        push_gap(&mut parts, old, new)?;
    }
    Ok(Value::Array(parts))
}

// As in LogicalUtf16, use the indexed endings rather than the raw LF bytes.
fn logical_width(text: &Text, range: Range<usize>) -> Result<usize, SerializationError> {
    if text.splits_raw_crlf(range.start) || text.splits_raw_crlf(range.end) {
        return Err(EditError::InvalidRange.into());
    }
    let mut cursor = text
        .cursor_range(range.start, range.end)
        .ok_or(EditError::InvalidRange)?;
    let mut width = 0;
    while let Some(part) = cursor.next() {
        width += if cursor.line_break() {
            1
        } else {
            part.encode_utf16().count()
        };
    }
    Ok(width)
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
            return Err(MAPPED_IMPORT);
        }
        let selections = value
            .get("selectionsAfter")
            .and_then(Value::as_array)
            .ok_or(INVALID)?
            .iter()
            .map(|selection| LogicalUtf16(&source).decode_selection(selection))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(changes) = value.get("changes") else {
            if index != 0 || value.get("startSelection").is_some() {
                return Err(INVALID);
            }
            branch.base_selections = Some(selections);
            break;
        };
        let (changes, target) = LogicalUtf16(&source).decode_changes(changes)?;
        branch.entries.push_front(Entry {
            changes,
            effects: Vec::new(),
            selection: LogicalUtf16(&target)
                .decode_selection(value.get("startSelection").ok_or(INVALID)?)?,
            opposite_selection: None,
            before: metadata.clone(),
            after: metadata.clone(),
            selections_after: selections,
            mapped: None,
        });
        source = target;
    }
    Ok(branch)
}

fn encode_selections(
    selections: &[EditorSelection],
    text: &Text,
) -> Result<Vec<Value>, SerializationError> {
    selections
        .iter()
        .map(|s| LogicalUtf16(text).encode_selection(s))
        .collect()
}
