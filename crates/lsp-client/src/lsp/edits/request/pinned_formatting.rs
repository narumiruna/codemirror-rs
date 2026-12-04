use serde_json::Value;

use crate::{Assoc, Change, MapMode, RangeTouch};

use super::{
    DocumentChanges, DocumentWorkspace, EditRequest, FeatureError, LspError, decode_text_edits,
    stale,
};

impl EditRequest<DocumentChanges> {
    /// Resolve a formatting reply with the pinned `formatDocument` map order.
    /// It maps both positions, tests the mapped range against the old edit
    /// geometry, then maps the range again. This can differ from [`Self::resolve`].
    /// A touched range cancels the batch. Invalid offsets, stale workspaces,
    /// and offsets that would split a surrogate pair or line break still reject.
    pub fn resolve_pinned(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
    ) -> Result<Option<DocumentChanges>, FeatureError> {
        if result.is_null() {
            return Ok(None);
        }
        let snapshot = &self.snapshot;
        let uri = &snapshot.uri;
        let source = snapshot.source();
        let mapping = snapshot.mapping(uri, source.version, workspace)?;
        if mapping.is_empty() {
            return self.resolve(workspace, result);
        }
        let file = workspace
            .file(uri)
            .ok_or_else(|| stale(uri, source.version, workspace))?;
        let old_index = source.index();
        let draft_index = source.position_lines.index(file.draft());
        let old = old_index.with_unit_starts();
        let draft = draft_index.with_unit_starts();
        let invalid = LspError::InvalidChangeSet;

        // A byte map can only reproduce the unit map when unchanged gaps have
        // the same logical lengths and their edges are representable.
        for (before, after) in mapping.gaps() {
            if old.width(before).map_err(|_| invalid.clone())?
                != draft.width(after).map_err(|_| invalid.clone())?
            {
                return Err(invalid.into());
            }
        }
        let map = |byte, assoc| {
            mapping
                .map_pos(byte, assoc, MapMode::Simple)
                .ok_or(invalid.clone())
        };
        let reinterpret = |byte| {
            let mapped = map(byte, Assoc::Before)?;
            draft
                .unit(mapped)
                .and_then(|unit| old.byte(unit))
                .map_err(|_| invalid.clone())
        };
        let editor = file
            .editor_state()
            .filter(|state| state.text().has_explicit_lines());
        let mut changes = Vec::new();
        for edit in decode_text_edits(result)? {
            let start = old_index.offset(edit.range.start)?;
            let end = old_index.offset(edit.range.end)?;
            if start > end {
                return Err(LspError::ReversedRange(edit.range).into());
            }
            let from = reinterpret(start)?;
            let to = reinterpret(end)?;
            if mapping.touches_range(from..to) != RangeTouch::None {
                return Ok(None);
            }
            let range = map(from, Assoc::After)?..map(to, Assoc::Before)?;
            changes.push(match editor {
                Some(editor) => Change::from_text(range, editor.to_text(&edit.new_text)),
                None => Change::new(range, edit.new_text),
            });
        }
        let changes = super::super::change_set(changes)?;
        changes.check(file.draft()).map_err(|_| invalid)?;
        Ok(Some(DocumentChanges {
            uri: uri.clone(),
            changes,
        }))
    }
}
