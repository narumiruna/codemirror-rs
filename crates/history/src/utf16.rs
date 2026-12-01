//! Headless undo and redo in UTF-16 code units, including positions between
//! surrogate halves. This path has no timed or explicit groups, selection-only
//! commands, extension hooks, or history serialization.
//!
//! Replay and deferred mapping follow CodeMirror commands 6.11.2.
//! See `docs/licenses/codemirror-commands.txt` for the upstream MIT notice.

use std::collections::VecDeque;

use codemirror_state::{
    Assoc, EditError,
    utf16::{ChangeDesc, ChangeSet, EditorSelection, EditorState},
};

const MIN_DEPTH: usize = 100;
const PRUNE_MARGIN: usize = 20;

type Branch = VecDeque<Entry>;

/// A UTF-16 editor state with bounded, delta-based edit history.
#[derive(Debug)]
pub struct History {
    state: EditorState,
    undo: Branch,
    redo: Branch,
}

impl History {
    pub fn new(state: EditorState) -> Self {
        Self {
            state,
            undo: Branch::new(),
            redo: Branch::new(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Apply changes and an optional selection measured in the result.
    /// A recorded edit creates one undo step and clears redo, even if it
    /// replaces text with identical text. An unrecorded edit maps both branches
    /// and can remove steps that it overwrites. Neither kind adds a step for
    /// an empty change set. If a recorded selection-only update follows an
    /// edit, its start selection is used when replaying back to this side.
    /// An error leaves the state and both branches unchanged.
    pub fn update(
        &mut self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
        add_to_history: bool,
    ) -> Result<(), EditError> {
        let has_selection = selection.is_some();
        let tr = self.state.update(changes, selection)?;
        if !changes.is_empty() {
            if add_to_history {
                let entry = Entry::new(tr.inverse, self.state.selection().clone());
                store(&mut self.undo, entry);
                self.redo.clear();
            } else {
                let undo = BranchMapping::prepare(&self.undo, 0, changes.desc().clone())?;
                let redo = BranchMapping::prepare(&self.redo, 0, changes.desc().clone())?;
                undo.apply(&mut self.undo);
                redo.apply(&mut self.redo);
            }
        } else if add_to_history
            && has_selection
            && let Some(entry) = self.undo.back_mut()
        {
            entry
                .first_selection_after
                .get_or_insert_with(|| self.state.selection().clone());
        }
        self.state = tr.state;
        Ok(())
    }

    /// Undo one edit and return the applied changes for mapping markers.
    /// `Ok(None)` means there is no edit to undo.
    pub fn undo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay(false)
    }

    /// Redo one edit and return the applied changes for mapping markers.
    /// Without a saved selection-only step, infer the caret from the selection
    /// before the edit, with association to the right of insertions.
    /// `Ok(None)` means there is no edit to redo.
    pub fn redo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay(true)
    }

    fn replay(&mut self, redo: bool) -> Result<Option<ChangeSet>, EditError> {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(entry) = source.back() else {
            return Ok(None);
        };
        let reverse_selection = entry.reverse_selection()?;
        let rest = entry
            .older_mapping
            .as_ref()
            .map(|map| BranchMapping::prepare(source, 1, map.clone()))
            .transpose()?;
        let tr = self
            .state
            .update(&entry.changes, Some(entry.selection.clone()))?;
        let applied = source.pop_back().expect("replaying the top entry").changes;
        if let Some(rest) = rest {
            rest.apply(source);
        }
        store(target, Entry::new(tr.inverse, reverse_selection));
        self.state = tr.state;
        Ok(Some(applied))
    }
}

fn store(branch: &mut Branch, entry: Entry) {
    // Match the pinned default pruning for a branch without a selection base.
    let len = branch.len();
    if len >= MIN_DEPTH + PRUNE_MARGIN {
        branch.drain(..len - MIN_DEPTH - 1);
    }
    branch.push_back(entry);
}

#[derive(Debug)]
struct Entry {
    changes: ChangeSet,
    /// Selection in the document after replay.
    selection: EditorSelection,
    /// Only the first post-edit selection is needed for edit replay.
    first_selection_after: Option<EditorSelection>,
    /// Remap older entries after replaying this one. Unit offsets need no
    /// geometry from the intermediate document and retain no extra text.
    older_mapping: Option<ChangeDesc>,
}

impl Entry {
    fn new(changes: ChangeSet, selection: EditorSelection) -> Self {
        Self {
            changes,
            selection,
            first_selection_after: None,
            older_mapping: None,
        }
    }

    fn reverse_selection(&self) -> Result<EditorSelection, EditError> {
        if let Some(selection) = &self.first_selection_after {
            return Ok(selection.clone());
        }
        self.selection
            .map_desc(&self.changes.desc().inverted(), Assoc::After)
    }

    fn map(&self, over: &ChangeDesc, carried: Option<EditorSelection>) -> Result<Self, EditError> {
        let changes = self.changes.map_desc(over, false)?;
        let after_replay = over.map(self.changes.desc(), true)?;
        let selection = self.selection.map_desc(&after_replay, Assoc::Before)?;
        let first_selection_after = self
            .first_selection_after
            .as_ref()
            .map(|selection| selection.map_desc(over, Assoc::Before))
            .transpose()?
            .or(carried);
        let older_mapping = match &self.older_mapping {
            Some(previous) => previous.compose(&after_replay)?,
            None => after_replay,
        };
        Ok(Self {
            changes,
            selection,
            first_selection_after,
            older_mapping: Some(older_mapping),
        })
    }
}

/// Like the byte branch, prepare just the first surviving event before
/// mutating the branch. Events below it keep their original offsets.
struct BranchMapping {
    len: usize,
    top: Option<Entry>,
}

impl BranchMapping {
    fn prepare(branch: &Branch, skip: usize, mut map: ChangeDesc) -> Result<Self, EditError> {
        let mut carried = None;
        for (index, entry) in branch.iter().enumerate().rev().skip(skip) {
            let entry = entry.map(&map, carried)?;
            if !entry.changes.is_empty() {
                return Ok(Self {
                    len: index + 1,
                    top: Some(entry),
                });
            }
            map = entry.older_mapping.expect("mapped entry has an older map");
            carried = entry.first_selection_after;
        }
        Ok(Self { len: 0, top: None })
    }

    fn apply(self, branch: &mut Branch) {
        branch.truncate(self.len);
        if let Some(top) = self.top {
            *branch.back_mut().expect("mapped top entry") = top;
        }
    }
}
