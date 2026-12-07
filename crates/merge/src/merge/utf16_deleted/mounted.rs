use std::{collections::HashMap, ops::Range, sync::Arc};

use crate::{
    ConfigurationError, EditError,
    utf16::{EditorState, Text},
};

use super::{
    Side, Utf16Chunk, Utf16MergeDeletedGap, Utf16MergeDeletedLine, deleted_rows, inline_chunk,
};

/// Immutable widget content. Read ranges from `original`, not from the live
/// document: a retained DOM node in 6.13.0 keeps its first rendered text.
#[derive(Debug)]
pub struct Utf16UnifiedWidget {
    /// State captured by the decoration. Use its language and highlighting
    /// configuration on first mount, even after a view reconfiguration.
    pub creation_state: EditorState,
    pub original: Text,
    pub lines: Vec<Utf16MergeDeletedLine>,
    pub gap: Option<Utf16MergeDeletedGap>,
    /// Accept and reject labels, in that order. None disables both buttons.
    pub controls: Option<Arc<[Vec<u16>; 2]>>,
    /// The installed language may highlight this widget's original text.
    pub syntax_highlight: bool,
}

/// A widget mounted at its *current* UTF-16 draft anchor. The same content
/// handle may be remounted at a different anchor or chunk index.
#[derive(Debug)]
pub struct Utf16MountedDeletion {
    pub at: usize,
    pub chunk: usize,
    pub widget: Arc<Utf16UnifiedWidget>,
}

#[derive(Debug)]
struct Entry {
    state: EditorState,
    captured: Utf16Chunk,
    hide: bool,
    highlight: bool,
    syntax: bool,
    controls: Option<Arc<[Vec<u16>; 2]>>,
    built: Option<Arc<Utf16UnifiedWidget>>,
}

/// Per-view deletion widgets, including descriptors that have never been
/// visible. Supply the initial state and each subsequent accepted state to
/// `update`, even if the viewport did not move. Use a fresh cache on remount.
#[derive(Default, Debug)]
pub struct Utf16UnifiedWidgets {
    chunks: Option<Arc<[Utf16Chunk]>>,
    entries: HashMap<usize, Entry>,
}

// Every key is owned by a captured chunk while it is in the table.
pub(super) fn key(chunk: &Utf16Chunk) -> usize {
    Arc::as_ptr(chunk.change_list()) as usize
}

impl Utf16UnifiedWidgets {
    pub(in crate::merge) fn body(&self, chunk: &Utf16Chunk) -> Option<Arc<Utf16UnifiedWidget>> {
        self.entries.get(&key(chunk))?.built.clone()
    }

    pub(in crate::merge) fn retains(&self, key: usize) -> bool {
        self.entries.contains_key(&key)
    }
    /// Return all deletion widgets whose anchors are in the inclusive render
    /// viewport (which may include host overscan). Remove unlisted mounts.
    /// Retained changes keep their descriptors and any previously built body.
    /// A first mount reads the *current* original at the *captured* offsets.
    /// If these are outside the original, return `InvalidFieldData` rather
    /// than build a partial widget. Rebuilt chunks never reuse old bodies.
    pub fn update(
        &mut self,
        state: &EditorState,
        viewport: Range<usize>,
    ) -> Result<Vec<Utf16MountedDeletion>, EditError> {
        let merge = crate::merge::unified_merge_state_utf16(state)?;
        self.update_cached(state, merge.as_deref(), viewport, |_| None)
    }

    pub(in crate::merge) fn update_cached(
        &mut self,
        state: &EditorState,
        merge: Option<&crate::merge::Utf16UnifiedMerge>,
        viewport: Range<usize>,
        cached: impl Fn(&Utf16Chunk) -> Option<Arc<Utf16UnifiedWidget>>,
    ) -> Result<Vec<Utf16MountedDeletion>, EditError> {
        if viewport.start > viewport.end || viewport.end > state.text().len() {
            return Err(EditError::InvalidRange);
        }
        let Some(merge) = merge else {
            *self = Self::default();
            return Ok(Vec::new());
        };
        if !self
            .chunks
            .as_ref()
            .is_some_and(|chunks| Arc::ptr_eq(chunks, merge.shared_chunks()))
        {
            let config = merge.config();
            let controls = config.merge_controls.unwrap_or(true).then(|| {
                Arc::new(
                    ["Accept", "Reject"]
                        .map(|label| state.phrase(&label.encode_utf16().collect::<Vec<_>>(), &[])),
                )
            });
            let mut old = std::mem::take(&mut self.entries);
            for ch in merge.chunks() {
                let id = key(ch);
                let entry = old.remove(&id).unwrap_or_else(|| Entry {
                    state: state.clone(),
                    captured: ch.clone(),
                    hide: config.allow_inline_diffs.unwrap_or(false)
                        && inline_chunk(merge.original(), state.text(), ch).is_some(),
                    highlight: config.highlight_changes.unwrap_or(true),
                    syntax: config.syntax_highlight_deletions.unwrap_or(true),
                    controls: controls.clone(),
                    built: None,
                });
                self.entries.insert(id, entry);
            }
            self.chunks = Some(merge.shared_chunks().clone());
        }
        let chunks = merge.chunks();
        let first = chunks.partition_point(|ch| ch.range(Side::B).start < viewport.start);
        let mut visible = Vec::new();
        for (i, ch) in chunks[first..].iter().enumerate() {
            let at = ch.range(Side::B).start;
            if at > viewport.end {
                break;
            }
            let entry = self
                .entries
                .get_mut(&key(ch))
                .expect("current widget descriptor");
            if let Some(shared) = cached(ch) {
                entry.built = Some(shared);
            }
            if entry.built.is_none() {
                let body = deleted_rows(
                    merge.original(),
                    &entry.captured,
                    entry.highlight,
                    entry.hide,
                    |gap| (gap, Some(gap.label(state))),
                )?;
                entry.built = Some(Arc::new(Utf16UnifiedWidget {
                    creation_state: entry.state.clone(),
                    original: merge.original().clone(),
                    syntax_highlight: entry.syntax
                        && !body.lines.is_empty()
                        && body.gap.is_none()
                        && entry.captured.range(Side::A).len() <= 3000,
                    lines: body.lines,
                    gap: body.gap,
                    controls: entry.controls.clone(),
                }));
            }
            visible.push(Utf16MountedDeletion {
                at,
                chunk: first + i,
                widget: entry.built.as_ref().unwrap().clone(),
            });
        }
        Ok(visible)
    }

    /// Expand the captured gap without changing either document. An obsolete
    /// or already expanded body is not actionable. Refresh before painting.
    pub fn expand(&mut self, body: &Arc<Utf16UnifiedWidget>) -> Result<bool, ConfigurationError> {
        if body.gap.is_none() {
            return Ok(false);
        }
        let Some(entry) = self
            .entries
            .values_mut()
            .find(|e| e.built.as_ref().is_some_and(|w| Arc::ptr_eq(w, body)))
        else {
            return Ok(false);
        };
        let rows = deleted_rows(
            &body.original,
            &entry.captured,
            entry.highlight,
            entry.hide,
            |gap| (gap, None),
        )?;
        entry.built = Some(Arc::new(Utf16UnifiedWidget {
            creation_state: body.creation_state.clone(),
            original: body.original.clone(),
            lines: rows.lines,
            gap: None,
            controls: body.controls.clone(),
            syntax_highlight: false,
        }));
        Ok(true)
    }
}
