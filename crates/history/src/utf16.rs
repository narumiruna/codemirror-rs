//! Headless undo and redo in UTF-16 code units, including positions between
//! surrogate halves. Use [`History::update_with_metadata`] for optional timed
//! grouping. This headless path has no extension hooks, inverted effects,
//! explicit group API, or custom join callback.
//!
//! Grouping, replay, and deferred mapping follow CodeMirror Commands 6.11.2.
//! See `docs/licenses/codemirror-commands.txt` for the upstream MIT notice.

use std::collections::VecDeque;

use codemirror_state::{
    Assoc, EditError,
    utf16::{ChangeDesc, ChangeSet, EditorSelection, EditorState},
};

mod grouping;
mod wire;

use grouping::Grouping;
pub use grouping::UpdateMetadata;

const MIN_DEPTH: usize = 100;
const PRUNE_MARGIN: usize = 20;
const MAX_SELECTIONS_PER_EVENT: usize = 200;

#[derive(Debug, Default)]
struct Branch {
    entries: VecDeque<Entry>,
    base_selections: Option<Vec<EditorSelection>>,
}

impl Branch {
    fn store(&mut self, entry: Entry, replace: bool) {
        if replace {
            self.entries.pop_back();
        }
        let len = self.entries.len() + usize::from(self.base_selections.is_some());
        if len >= MIN_DEPTH + PRUNE_MARGIN {
            let base = usize::from(self.base_selections.take().is_some());
            self.entries.drain(..len - MIN_DEPTH - 1 - base);
        }
        self.entries.push_back(entry);
    }

    fn selections_after(&self) -> &[EditorSelection] {
        match self.entries.back() {
            Some(entry) => &entry.selections_after,
            None => self.base_selections.as_deref().unwrap_or_default(),
        }
    }

    fn selections_after_mut(&mut self) -> &mut Vec<EditorSelection> {
        match self.entries.back_mut() {
            Some(entry) => &mut entry.selections_after,
            None => self.base_selections.get_or_insert_with(Vec::new),
        }
    }

    fn add_selection(&mut self, selection: &EditorSelection) {
        let selections = self.selections_after_mut();
        if selections
            .last()
            .is_some_and(|previous| previous.equals(selection, false))
        {
            return;
        }
        // The pinned limit applies to the previous selections, before pushing.
        selections.drain(..selections.len().saturating_sub(MAX_SELECTIONS_PER_EVENT));
        selections.push(selection.clone());
    }
}

/// A UTF-16 editor state with bounded, delta-based edit history.
#[derive(Debug)]
pub struct History {
    state: EditorState,
    undo: Branch,
    redo: Branch,
    grouping: Grouping,
}

impl History {
    pub fn new(state: EditorState) -> Self {
        Self {
            state,
            undo: Branch::default(),
            redo: Branch::default(),
            grouping: Grouping::default(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.entries.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.entries.len()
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
        self.update_with_metadata(
            changes,
            selection,
            add_to_history,
            UpdateMetadata::default(),
        )
    }

    /// Set the maximum elapsed time (in milliseconds, exclusive) for a timed
    /// join. The default is 500. This setting is not stored in history JSON.
    pub fn set_new_group_delay(&mut self, milliseconds: u64) {
        self.grouping.delay = milliseconds;
    }

    /// Apply an update with caller-supplied grouping metadata. Within the
    /// delay, eligible edits can join if their changes touch in the shared
    /// document and no selection steps follow the previous edit. A selection
    /// step can join if its `select` event name and start-selection shape
    /// match the previous step. An `input.type.compose` continuation can join
    /// without either adjacency or the delay check, even after a selection
    /// step. Successful replay resets the grouping clock to zero.
    /// An error leaves the state, both branches, and grouping unchanged.
    pub fn update_with_metadata(
        &mut self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
        add_to_history: bool,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        let has_selection = selection.is_some();
        let tr = self.state.update(changes, selection)?;
        let mut grouping = self.grouping.clone();
        if metadata.isolate_before() {
            grouping.isolate();
        }
        let before = self.state.selection();
        if add_to_history {
            if !changes.is_empty() {
                let mut entry = Entry::new(tr.inverse, before.clone());
                let mut replace = false;
                if let Some(previous) = self.undo.entries.back()
                    && grouping.joins_edit(previous, &entry.changes, metadata)
                {
                    entry.changes = entry.changes.compose(&previous.changes)?;
                    entry.selection.clone_from(&previous.selection);
                    entry.older_mapping.clone_from(&previous.older_mapping);
                    replace = true;
                }
                self.undo.store(entry, replace);
                self.redo = Branch::default();
                grouping.record(metadata);
            } else if has_selection
                && !grouping.joins_selection(self.undo.selections_after().last(), before, metadata)
            {
                self.undo.add_selection(before);
                grouping.record(metadata);
            }
            if metadata.isolate_after() {
                grouping.isolate();
            }
        } else if !changes.is_empty() {
            let undo = BranchMapping::prepare(&self.undo, 0, changes.desc().clone())?;
            let redo = BranchMapping::prepare(&self.redo, 0, changes.desc().clone())?;
            undo.apply(&mut self.undo);
            redo.apply(&mut self.redo);
        }
        self.state = tr.state;
        self.grouping = grouping;
        Ok(())
    }

    /// Undo one edit group and return the applied changes for mapping markers.
    /// A group whose edits canceled can return an empty change set.
    /// `Ok(None)` means there is no edit to undo.
    pub fn undo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay(false)
    }

    /// Redo one edit group and return the applied changes for mapping markers.
    /// Without a saved selection-only step, infer the caret from the selection
    /// before the edit, with association to the right of insertions.
    /// `Ok(None)` means there is no edit to redo.
    pub fn redo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay(true)
    }

    /// Whether the top undo event has an undoable selection-only step.
    pub fn can_undo_selection(&self) -> bool {
        !self.undo.selections_after().is_empty()
    }

    /// Whether the top redo event has a redoable selection-only step.
    pub fn can_redo_selection(&self) -> bool {
        !self.redo.selections_after().is_empty()
    }

    /// Undo a selection-only step, or an edit if none is available on top.
    /// An empty returned change set means that no text changed.
    /// `Ok(None)` means there was no selection or edit to undo.
    pub fn undo_selection(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay_selection(false)
    }

    /// Redo a selection-only step, or an edit if none is available on top.
    /// An empty returned change set means that no text changed.
    /// `Ok(None)` means there was no selection or edit to redo.
    pub fn redo_selection(&mut self) -> Result<Option<ChangeSet>, EditError> {
        self.replay_selection(true)
    }

    fn replay_selection(&mut self, redo: bool) -> Result<Option<ChangeSet>, EditError> {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(selection) = source.selections_after().last() else {
            return self.replay(redo);
        };
        let changes = ChangeSet::of(self.state.text().len(), [])?;
        let next = self.state.update(&changes, Some(selection.clone()))?;
        source.selections_after_mut().pop();
        target.add_selection(self.state.selection());
        self.state = next.state;
        self.grouping.reset();
        Ok(Some(changes))
    }

    fn replay(&mut self, redo: bool) -> Result<Option<ChangeSet>, EditError> {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(entry) = source.entries.back() else {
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
        let applied = source
            .entries
            .pop_back()
            .expect("replaying the top entry")
            .changes;
        if let Some(rest) = rest {
            rest.apply(source);
        }
        if applied.is_empty() {
            // A canceled group still replays its start selection. Commands
            // records that replay as a selection-only step on the other side.
            target.add_selection(self.state.selection());
        } else {
            target.store(Entry::new(tr.inverse, reverse_selection), false);
        }
        self.state = tr.state;
        self.grouping.reset();
        Ok(Some(applied))
    }
}

#[derive(Debug)]
struct Entry {
    changes: ChangeSet,
    /// Selection in the document after replay.
    selection: EditorSelection,
    /// Post-edit selections, including those not used by edit replay.
    selections_after: Vec<EditorSelection>,
    /// Remap older entries after replaying this one. Unit offsets need no
    /// geometry from the intermediate document and retain no extra text.
    older_mapping: Option<ChangeDesc>,
}

impl Entry {
    fn new(changes: ChangeSet, selection: EditorSelection) -> Self {
        Self {
            changes,
            selection,
            selections_after: Vec::new(),
            older_mapping: None,
        }
    }

    fn reverse_selection(&self) -> Result<EditorSelection, EditError> {
        if let Some(selection) = self.selections_after.first() {
            return Ok(selection.clone());
        }
        self.selection
            .map_desc(&self.changes.desc().inverted(), Assoc::After)
    }

    fn map(&self, over: &ChangeDesc, carried: Vec<EditorSelection>) -> Result<Self, EditError> {
        let changes = self.changes.map_desc(over, false)?;
        let after_replay = over.map(self.changes.desc(), true)?;
        let selection = self.selection.map_desc(&after_replay, Assoc::Before)?;
        let selections_after = map_selections(&self.selections_after, over, carried)?;
        let older_mapping = match &self.older_mapping {
            Some(previous) => previous.compose(&after_replay)?,
            None => after_replay,
        };
        Ok(Self {
            changes,
            selection,
            selections_after,
            older_mapping: Some(older_mapping),
        })
    }
}

fn map_selections(
    selections: &[EditorSelection],
    over: &ChangeDesc,
    carried: Vec<EditorSelection>,
) -> Result<Vec<EditorSelection>, EditError> {
    if selections.is_empty() {
        return Ok(carried);
    }
    let mut mapped = selections
        .iter()
        .map(|selection| selection.map_desc(over, Assoc::Before))
        .collect::<Result<Vec<_>, _>>()?;
    mapped.extend(carried);
    Ok(mapped)
}

/// Prepare just the first surviving event before mutating the branch.
/// Events below it keep their original offsets.
enum BranchMapping {
    Top { index: usize, entry: Entry },
    Base(Vec<EditorSelection>),
}

impl BranchMapping {
    fn prepare(branch: &Branch, skip: usize, mut map: ChangeDesc) -> Result<Self, EditError> {
        let mut carried = Vec::new();
        for (index, entry) in branch.entries.iter().enumerate().rev().skip(skip) {
            let entry = entry.map(&map, carried)?;
            if !entry.changes.is_empty() {
                return Ok(Self::Top { index, entry });
            }
            map = entry.older_mapping.expect("mapped entry has an older map");
            carried = entry.selections_after;
        }
        let base = branch.base_selections.as_deref().unwrap_or_default();
        Ok(Self::Base(map_selections(base, &map, carried)?))
    }

    fn apply(self, branch: &mut Branch) {
        match self {
            Self::Top { index, entry } => {
                branch.entries.truncate(index + 1);
                branch.entries[index] = entry;
            }
            Self::Base(selections) => {
                branch.entries.clear();
                branch.base_selections = (!selections.is_empty()).then_some(selections);
            }
        }
    }
}
