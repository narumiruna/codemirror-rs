use std::ops::Range;

use crate::{
    ChangeSet, EditError, EditorSelection, SelectionRange, Text,
    line_projection::{EditorOffsets, keeps_separate_breaks, splits_crlf},
};

fn legal_position(source: &str, at: usize) -> bool {
    source.is_char_boundary(at) && !splits_crlf(source, at)
}

fn legal_text_position(source: &Text, at: usize) -> bool {
    source.is_char_boundary(at) && !source.splits_raw_crlf(at)
}

pub(super) fn legal_range(source: &Text, range: &Range<usize>) -> bool {
    range.start <= range.end
        && legal_text_position(source, range.start)
        && legal_text_position(source, range.end)
}

pub(super) fn check_break_joins(source: &Text, changes: &ChangeSet) -> Result<(), EditError> {
    if !source.has_explicit_lines() {
        return keeps_separate_breaks(source.as_str(), changes)
            .then_some(())
            .ok_or(EditError::InvalidRange);
    }
    // A content CR and an explicit LF remain separate after a splice. Check
    // only the resulting splice boundaries for newly joined raw endings.
    let mut result = source.clone();
    changes.apply_to(&mut result)?;
    let (mut old, mut new) = (0, 0);
    for (range, insert) in changes.text_changes() {
        new += range.start - old;
        if result.splits_raw_crlf(new) || result.splits_raw_crlf(new + insert.len()) {
            return Err(EditError::InvalidRange);
        }
        old = range.end;
        new += insert.len();
    }
    Ok(())
}

pub(super) struct LogicalOffsets<'a> {
    source: &'a str,
    stored: Option<&'a Text>,
    pub(super) editor: EditorOffsets,
    len: usize,
}

impl<'a> LogicalOffsets<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self::with_source(source, None)
    }

    pub(super) fn for_text(source: &'a Text) -> Self {
        Self::with_source(source.as_str(), Some(source))
    }

    fn with_source(source: &'a str, stored: Option<&'a Text>) -> Self {
        let editor = stored.map_or_else(|| EditorOffsets::new(source), EditorOffsets::for_text);
        let len = editor.editor(source.len());
        Self {
            source,
            stored,
            editor,
            len,
        }
    }

    fn is_boundary(&self, at: usize) -> bool {
        self.stored.map_or_else(
            || legal_position(self.source, at),
            |source| legal_text_position(source, at),
        )
    }

    pub(super) fn source_at(&self, at: usize) -> Option<usize> {
        if at > self.len {
            return None;
        }
        let byte = self.editor.source(at);
        self.is_boundary(byte).then_some(byte)
    }
}

pub(super) struct EditOffsets<'a> {
    old: &'a LogicalOffsets<'a>,
    inserted: &'a LogicalOffsets<'a>,
    range: Range<usize>,
    pub(super) units: Range<usize>,
}

impl<'a> EditOffsets<'a> {
    pub(super) fn new(
        old: &'a LogicalOffsets<'a>,
        inserted: &'a LogicalOffsets<'a>,
        range: Range<usize>,
    ) -> Self {
        let units = old.editor.editor(range.start)..old.editor.editor(range.end);
        Self {
            old,
            inserted,
            range,
            units,
        }
    }

    pub(super) fn editor_after(&self, at: usize) -> Option<usize> {
        if at <= self.range.start {
            return self.old.is_boundary(at).then(|| self.old.editor.editor(at));
        }
        let local = at - self.range.start;
        if local <= self.inserted.source.len() {
            return self
                .inserted
                .is_boundary(local)
                .then(|| self.units.start + self.inserted.editor.editor(local));
        }
        let old = self
            .range
            .end
            .checked_add(local - self.inserted.source.len())?;
        self.old
            .is_boundary(old)
            .then(|| self.old.editor.editor(old) - self.units.len() + self.inserted.len)
    }

    pub(super) fn source_after(&self, at: usize) -> Option<usize> {
        if at <= self.units.start {
            return self.old.source_at(at);
        }
        let local = at - self.units.start;
        if local <= self.inserted.len {
            return self
                .inserted
                .source_at(local)
                .map(|byte| self.range.start + byte);
        }
        let old = self.units.end.checked_add(local - self.inserted.len)?;
        let source = self.old.source_at(old)?;
        Some(source - self.range.len() + self.inserted.source.len())
    }
}

/// Check a byte position in the concatenation of the unchanged prefix,
/// inserted text, and unchanged suffix. The caller first rejects edits
/// that join a new CRLF across any of the three segments.
pub(super) fn legal_after_edit(
    source: &Text,
    range: &Range<usize>,
    insert: &Text,
    at: usize,
) -> bool {
    if at <= range.start {
        return legal_text_position(source, at);
    }
    let local = at - range.start;
    if local <= insert.len() {
        return legal_text_position(insert, local);
    }
    range
        .end
        .checked_add(local - insert.len())
        .is_some_and(|old| legal_text_position(source, old))
}

pub(super) fn replace_main_selection(
    selection: &EditorSelection,
    main: SelectionRange,
    original: &LogicalOffsets<'_>,
    edit: &EditOffsets<'_>,
    logical: bool,
) -> Result<EditorSelection, EditError> {
    let map = |at| {
        if !original.is_boundary(at) {
            return Err(EditError::InvalidSelection);
        }
        if logical {
            // The pin keeps secondary selection coordinates in editor units,
            // not bytes, when the host only sets a new primary selection.
            edit.source_after(original.editor.editor(at))
                .ok_or(EditError::InvalidSelection)
        } else {
            edit.editor_after(at)
                .map(|_| at)
                .ok_or(EditError::InvalidSelection)
        }
    };
    let ranges = selection
        .ranges()
        .iter()
        .enumerate()
        .map(|(i, range)| {
            if i == selection.main_index() {
                return Ok(main);
            }
            let (anchor, head) = (map(range.anchor())?, map(range.head())?);
            Ok(if range.undirectional() && anchor != head {
                EditorSelection::undirectional_range(anchor.min(head), anchor.max(head))
            } else {
                EditorSelection::range(
                    anchor,
                    head,
                    range.goal_column(),
                    range.bidi_level(),
                    range.assoc(),
                )
            })
        })
        .collect::<Result<_, EditError>>()?;
    EditorSelection::new(ranges, selection.main_index())
}
