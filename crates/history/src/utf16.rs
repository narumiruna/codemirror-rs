//! Headless undo and redo in UTF-16 code units, including positions between
//! surrogate halves. Use [`History::update_with_metadata`] for optional timed
//! grouping. Set the minimum branch depth, grouping delay, and edit join
//! predicate on [`History`]. Use [`History::dispatch`] to resolve configured
//! transaction hooks before recording an edit, and [`History::add_inverter`]
//! to record effects. This path has no explicit group API.
//!
//! Grouping, replay, and deferred mapping follow CodeMirror Commands 6.11.2.
//! See `docs/licenses/codemirror-commands.txt` for the upstream MIT notice.

use std::collections::VecDeque;

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangeDesc, ChangeSet, EditorSelection, EditorState, StateEffect, Transaction,
        TransactionPlan,
    },
};

mod grouping;
mod replay;
mod wire;

pub use grouping::UpdateMetadata;
use grouping::{Config, Grouping};
pub use replay::HistoryUpdate;
use replay::Inverters;

const PRUNE_MARGIN: usize = 20;
const MAX_SELECTIONS_PER_EVENT: usize = 200;

#[derive(Debug, Default)]
struct Branch {
    entries: VecDeque<Entry>,
    base_selections: Option<Vec<EditorSelection>>,
}

impl Branch {
    fn store(&mut self, entry: Entry, replace: bool, min_depth: usize) {
        if replace {
            self.entries.pop_back();
        }
        // The pinned threshold counts a selection-only base, even if empty.
        let len = self.entries.len() + usize::from(self.base_selections.is_some());
        let excess = len.saturating_sub(min_depth);
        if excess >= PRUNE_MARGIN {
            let base = usize::from(self.base_selections.take().is_some());
            self.entries.drain(..excess - 1 - base);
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
    config: Config,
    inverters: Inverters,
}

impl History {
    /// Create empty history with the default depth, delay, and adjacency rule.
    pub fn new(state: EditorState) -> Self {
        Self {
            state,
            undo: Branch::default(),
            redo: Branch::default(),
            grouping: Grouping::default(),
            config: Config::default(),
            inverters: Inverters::default(),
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

    /// Set the minimum depth per branch. The default is 100. If storing an
    /// edit event would leave more than `depth + 20` entries, discard the
    /// oldest entries to keep `depth + 2`. A selection-only base, if present,
    /// counts toward the limit. This setting does not trim existing history
    /// until an edit event is stored, and is not stored in history JSON.
    pub fn set_min_depth(&mut self, depth: usize) {
        self.config.min_depth = depth;
    }

    /// Set the maximum elapsed time (in milliseconds, exclusive) for a timed
    /// join. The default is 500. This setting is not stored in history JSON.
    pub fn set_new_group_delay(&mut self, milliseconds: u64) {
        self.config.delay = milliseconds;
    }

    /// Replace the default adjacency rule for eligible timed edit joins.
    /// The predicate receives the accepted forward changes, bound to the
    /// starting document's UTF-16 length, the update metadata, and whether
    /// the changes touch the previous edit. Return `true` to join.
    ///
    /// The predicate runs only for a recorded edit with a preceding nonempty
    /// edit, no intervening selection steps, and matching time and user-event
    /// checks. A composition continuation can still join if the predicate
    /// rejects it or is skipped. History JSON does not store the predicate.
    pub fn set_join_to_event(
        &mut self,
        join: impl Fn(&ChangeSet, UpdateMetadata<'_>, bool) -> bool + Send + Sync + 'static,
    ) {
        self.config.join_to_event = Some(Box::new(join));
    }

    /// Apply accepted changes with caller-supplied grouping metadata. Within
    /// the delay, eligible edits can join under the configured join rule if
    /// no selection steps follow the previous edit. A selection step can
    /// join if its `select` event name and start-selection shape match the
    /// previous step. A timed `input.type.compose` continuation can join
    /// even when the delay or join rule disallows it, or after a selection
    /// step. Successful replay resets the grouping clock to zero.
    /// An error leaves the state, both branches, and grouping unchanged.
    pub fn update_with_metadata(
        &mut self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
        add_to_history: bool,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        let plan = TransactionPlan {
            selection,
            ..TransactionPlan::new(changes.clone())
        };
        let tr = plan.clone().apply(&self.state)?;
        self.record(&plan, &tr, add_to_history, metadata)
    }

    fn record(
        &mut self,
        plan: &TransactionPlan,
        tr: &Transaction,
        add_to_history: bool,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        let changes = &plan.changes;
        let mut grouping = self.grouping.clone();
        if metadata.isolate_before() {
            grouping.isolate();
        }
        let before = self.state.selection();
        if add_to_history {
            let effects = self.inverters.run(&self.state, plan, tr);
            if !changes.is_empty() || !effects.is_empty() {
                let mut entry = Entry::new(tr.inverse.clone(), before.clone(), effects);
                let mut replace = false;
                if let Some(previous) = self.undo.entries.back()
                    && grouping.joins_edit(previous, changes, metadata, &self.config)
                {
                    entry.changes = entry.changes.compose(&previous.changes)?;
                    entry.effects = StateEffect::map_all(&entry.effects, previous.changes.desc());
                    entry.effects.extend(previous.effects.iter().cloned());
                    entry.selection.clone_from(&previous.selection);
                    entry.older_mapping.clone_from(&previous.older_mapping);
                    replace = true;
                }
                self.undo.store(entry, replace, self.config.min_depth);
                self.redo = Branch::default();
                grouping.record(metadata);
            } else if plan.selection.is_some()
                && !grouping.joins_selection(
                    self.undo.selections_after().last(),
                    before,
                    metadata,
                    &self.config,
                )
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
        self.state.clone_from(&tr.state);
        self.grouping = grouping;
        Ok(())
    }

    /// Undo one edit group and return the applied changes for mapping markers.
    /// A group whose edits canceled can return an empty change set.
    /// `Ok(None)` means there is no edit to undo.
    pub fn undo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self.undo_transaction()?.map(|update| update.changes))
    }

    /// Redo one edit group and return the applied changes for mapping markers.
    /// Without a saved selection-only step, infer the caret from the selection
    /// before the edit, with association to the right of insertions.
    /// `Ok(None)` means there is no edit to redo.
    pub fn redo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self.redo_transaction()?.map(|update| update.changes))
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
        Ok(self
            .undo_selection_transaction()?
            .map(|update| update.changes))
    }

    /// Redo a selection-only step, or an edit if none is available on top.
    /// An empty returned change set means that no text changed.
    /// `Ok(None)` means there was no selection or edit to redo.
    pub fn redo_selection(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self
            .redo_selection_transaction()?
            .map(|update| update.changes))
    }
}

#[derive(Debug)]
struct Entry {
    changes: ChangeSet,
    effects: Vec<StateEffect>,
    /// Selection in the document after replay.
    selection: EditorSelection,
    /// Post-edit selections, including those not used by edit replay.
    selections_after: Vec<EditorSelection>,
    /// Remap older entries after replaying this one. Unit offsets need no
    /// geometry from the intermediate document and retain no extra text.
    older_mapping: Option<ChangeDesc>,
}

impl Entry {
    fn new(changes: ChangeSet, selection: EditorSelection, effects: Vec<StateEffect>) -> Self {
        Self {
            changes,
            effects,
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
            effects: StateEffect::map_all(&self.effects, over),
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
            if !entry.changes.is_empty() || !entry.effects.is_empty() {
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
