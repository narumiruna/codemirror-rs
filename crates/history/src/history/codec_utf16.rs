use std::ops::Range;

use serde_json::{Value, json};

use crate::{
    Change, ChangeDesc, ChangeSet, EditError, EditorSelection, EditorState, LogicalUtf16,
    SelectionRange, SerializationError, Text,
};

use super::{
    History,
    branch::{Branch, Entry, map_selections},
    geometry::Geometry,
    mapping::DeferredMapping,
};

const INVALID: SerializationError = SerializationError::InvalidFormat("UTF-16 history");
const SPLIT_VIRTUAL_GAP: SerializationError = SerializationError::InvalidFormat(
    "UTF-16 history: split unchanged sections in opaque geometry",
);

impl<M: Clone> History<M> {
    /// Encode only CodeMirror's history field, with UTF-16 coordinates and
    /// explicit line arrays. This is separate from the byte format of [`Self::to_json`].
    ///
    /// Count each recorded CRLF ending as one unit. Keep CR and LF that are
    /// line content. Export deferred mappings, but reject byte-only mappings
    /// restored by [`Self::from_json`]. Reject any section or stored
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
    /// field. Retain deferred mappings without inventing bytes for spans that
    /// the mappings removed. Reject split unchanged sections in documents with
    /// opaque spans, changes that join bytes into a raw CRLF across a section
    /// boundary, and positions that split a known surrogate pair. Inserted lines
    /// must contain valid Unicode scalars.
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
    let mut source = Geometry::Known(text.clone());
    for entry in branch.entries.iter().rev() {
        let (changes, target) = encode_changes(&entry.changes, &source)?;
        let mut value = json!({
            "changes": changes,
            "startSelection": encode_selection(&entry.selection, &target)?,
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

// Interleave the public range iterators without combining adjacent sections.
fn sections(desc: &ChangeDesc) -> impl Iterator<Item = (Range<usize>, Range<usize>, bool)> {
    let mut gaps = desc.gaps().peekable();
    let mut changes = desc.changed_ranges().peekable();
    std::iter::from_fn(move || {
        if gaps
            .peek()
            .is_some_and(|(old, _)| changes.peek().is_none_or(|(next, _)| old.end <= next.start))
        {
            gaps.next().map(|(old, new)| (old, new, false))
        } else {
            changes.next().map(|(old, new)| (old, new, true))
        }
    })
}

fn encode_mapping(
    mapping: &ChangeDesc,
    before: &Geometry,
    after: &Geometry,
) -> Result<Value, SerializationError> {
    let mut parts = Vec::new();
    for (old, new, changed) in sections(mapping) {
        let left = before.width(old)?;
        let right = after.width(new)?;
        if !changed && left != right {
            return Err(EditError::InvalidRange.into());
        }
        parts.extend([
            Value::from(left),
            if changed {
                Value::from(right)
            } else {
                Value::from(-1)
            },
        ]);
    }
    Ok(Value::Array(parts))
}

fn decode_mapping(
    value: &Value,
    after: &Geometry,
) -> Result<(DeferredMapping, Geometry), SerializationError> {
    let logical = ChangeDesc::from_json(value)?;
    let mut pos = 0;
    let mut parts = Vec::new();
    let mut removed = Vec::new();
    for (old, new, changed) in sections(&logical) {
        let end = after.end_at(pos, new.len())?;
        let span = end - pos;
        if changed {
            parts.extend([Value::from(old.len()), Value::from(span)]);
            removed.push(Geometry::opaque(old.len()));
        } else {
            parts.extend([Value::from(span), Value::from(-1)]);
        }
        pos = end;
    }
    if pos != after.len() {
        return Err(EditError::MismatchedLength.into());
    }
    let desc = ChangeDesc::from_json(&Value::Array(parts))?;
    let mapping = DeferredMapping::from_utf16(desc, removed);
    let before = mapping.source(after)?;
    // Reversing a splice must not join CR and raw LF across a section.
    if sections(&mapping.desc).any(|(old, _, _)| !before.is_boundary(old.end, true)) {
        return Err(EditError::InvalidRange.into());
    }
    Ok((mapping, before))
}

fn decode<M: Clone>(
    value: &Value,
    text: &Text,
    metadata: &M,
) -> Result<Branch<M>, SerializationError> {
    let mut branch = Branch::default();
    // Keep the stored branch lazy. Separately walk the reachable branch to
    // check all boundaries that will be used in an actual replay.
    let mut source = Geometry::Known(text.clone());
    let mut reachable = source.clone();
    let mut pending = None;
    for (index, value) in value.as_array().ok_or(INVALID)?.iter().enumerate().rev() {
        let selections = value
            .get("selectionsAfter")
            .and_then(Value::as_array)
            .ok_or(INVALID)?
            .iter()
            .map(|selection| decode_selection(selection, &source))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(changes) = value.get("changes") else {
            if index != 0 || value.get("startSelection").is_some() || value.get("mapped").is_some()
            {
                return Err(INVALID);
            }
            if let Some(mapping) = &pending {
                for selection in map_selections(&selections, mapping)? {
                    selection.check(|pos| reachable.is_boundary(pos, true))?;
                }
            }
            branch.base_selections = Some(selections);
            break;
        };
        let (changes, target) = decode_changes(changes, &source)?;
        let selection = decode_selection(value.get("startSelection").ok_or(INVALID)?, &target)?;
        let (mapped, older) = if let Some(value) = value.get("mapped") {
            let (mapping, older) = decode_mapping(value, &target)?;
            (Some(mapping), older)
        } else {
            (None, target.clone())
        };
        let entry = Entry {
            changes,
            effects: Vec::new(),
            selection,
            opposite_selection: None,
            before: metadata.clone(),
            after: metadata.clone(),
            selections_after: selections,
            mapped,
        };
        if let Some(mapping) = &pending {
            let (replay, _) = entry.map(mapping, Ok(source))?;
            for selection in &replay.selections_after {
                selection.check(|pos| reachable.is_boundary(pos, true))?;
            }
            let next = reachable.apply(&replay.changes)?;
            check_sections(&replay.changes, &reachable, &next)?;
            if !replay.is_empty() {
                replay.selection.check(|pos| next.is_boundary(pos, true))?;
            }
            reachable = next;
            pending = replay.mapped.map(|mapping| mapping.desc);
        } else {
            reachable = target;
            pending = entry.mapped.as_ref().map(|mapping| mapping.desc.clone());
        }
        branch.entries.push_front(entry);
        source = older;
    }
    Ok(branch)
}

fn check_sections(
    changes: &ChangeSet,
    source: &Geometry,
    target: &Geometry,
) -> Result<(), EditError> {
    let desc = changes.desc(source.len())?;
    for (old, new, _) in sections(&desc) {
        if !source.is_boundary(old.start, true)
            || !source.is_boundary(old.end, true)
            || !target.is_boundary(new.start, true)
            || !target.is_boundary(new.end, true)
        {
            return Err(EditError::InvalidRange);
        }
    }
    Ok(())
}

fn decode_changes(
    value: &Value,
    source: &Geometry,
) -> Result<(ChangeSet, Geometry), SerializationError> {
    if let Some(text) = source.known() {
        let (changes, target) = LogicalUtf16(text).decode_changes(value)?;
        return Ok((changes, Geometry::Known(target)));
    }
    let mut changes = Vec::new();
    let mut pos = 0;
    let mut previous_gap = false;
    for part in value.as_array().ok_or(INVALID)? {
        let (size, lines) = if let Some(parts) = part.as_array() {
            let (size, lines) = parts.split_first().ok_or(INVALID)?;
            (size, Some(lines))
        } else {
            (part, None)
        };
        let size = usize::try_from(size.as_u64().ok_or(INVALID)?)
            .map_err(|_| SerializationError::LengthOverflow)?;
        let end = source.end_at(pos, size)?;
        if let Some(lines) = lines {
            let lines = lines
                .iter()
                .map(|line| line.as_str().ok_or(INVALID))
                .collect::<Result<Vec<_>, _>>()?;
            changes.push(Change::from_text(pos..end, Text::from_lines(&lines)));
        } else {
            if size == 0 {
                return Err(INVALID);
            }
            // The public constructor cannot preserve a split unchanged section
            // without a concrete document. Do not silently normalize the wire.
            if previous_gap {
                return Err(SPLIT_VIRTUAL_GAP);
            }
        }
        previous_gap = lines.is_none();
        pos = end;
    }
    if pos != source.len() {
        return Err(EditError::MismatchedLength.into());
    }
    let (changes, _) = ChangeSet::from_ordered_changes(changes).into_scoped(pos)?;
    let target = source.apply(&changes)?;
    check_sections(&changes, source, &target)?;
    Ok((changes, target))
}

fn encode_changes(
    changes: &ChangeSet,
    source: &Geometry,
) -> Result<(Value, Geometry), SerializationError> {
    if let Some(text) = source.known() {
        let (value, target) = LogicalUtf16(text).encode_changes(changes)?;
        return Ok((value, Geometry::Known(target)));
    }
    let target = source.apply(changes)?;
    check_sections(changes, source, &target)?;
    let desc = changes.desc(source.len())?;
    let mut inserts = changes.text_changes();
    let parts = sections(&desc)
        .map(|(old, _, changed)| {
            let width = Value::from(source.width(old)?);
            if !changed {
                return Ok(width);
            }
            let (_, insert) = inserts.next().expect("section matches an edit");
            let mut part = vec![width];
            if !insert.is_empty() {
                part.extend(insert.iter_lines().map(Value::from));
            }
            Ok(Value::Array(part))
        })
        .collect::<Result<Vec<_>, SerializationError>>()?;
    Ok((Value::Array(parts), target))
}

fn convert_selection(
    selection: &EditorSelection,
    mut convert: impl FnMut(usize) -> Result<usize, SerializationError>,
) -> Result<EditorSelection, SerializationError> {
    let ranges = selection
        .ranges()
        .iter()
        .map(|range| {
            let span = range.range();
            let from = convert(span.start)?;
            let to = convert(span.end)?;
            Ok(if range.anchor() <= range.head() {
                SelectionRange::new(from, to)
            } else {
                SelectionRange::new(to, from)
            })
        })
        .collect::<Result<Vec<_>, SerializationError>>()?;
    Ok(EditorSelection::new(ranges, selection.main_index())?)
}

fn decode_selection(
    value: &Value,
    source: &Geometry,
) -> Result<EditorSelection, SerializationError> {
    if let Some(text) = source.known() {
        return LogicalUtf16(text).decode_selection(value);
    }
    let (mut offset, mut units) = (0, 0);
    convert_selection(&EditorSelection::from_json(value)?, |pos| {
        offset = source.end_at(offset, pos - units)?;
        units = pos;
        Ok(offset)
    })
}

fn encode_selection(
    selection: &EditorSelection,
    source: &Geometry,
) -> Result<Value, SerializationError> {
    if let Some(text) = source.known() {
        return LogicalUtf16(text).encode_selection(selection);
    }
    let (mut offset, mut units) = (0, 0);
    Ok(convert_selection(selection, |pos| {
        units += source.width(offset..pos)?;
        offset = pos;
        Ok(units)
    })?
    .to_json())
}

fn encode_selections(
    selections: &[EditorSelection],
    source: &Geometry,
) -> Result<Vec<Value>, SerializationError> {
    selections
        .iter()
        .map(|s| encode_selection(s, source))
        .collect()
}
