//! UTF-16 history data and transitions, independent of editor snapshots.

use std::{collections::VecDeque, sync::Arc};

use codemirror_state::{
    Assoc, EditError,
    utf16::{ChangeDesc, ChangeSet, EffectMapping, StateEffect},
};

use super::{UpdateMetadata, grouping::Grouping, selection::StoredSelection as EditorSelection};

#[cfg(test)]
mod tests;

const PRUNE_MARGIN: usize = 20;
const MAX_SELECTIONS_PER_EVENT: usize = 200;

type Selections = Option<Arc<Vec<EditorSelection>>>;

/// A draft can share its branches with an older journal. Changing a shared
/// branch copies its deque of handles, not its edits or selection stacks.
#[derive(Clone, Debug, Default)]
pub(super) struct Journal {
    undo: Arc<Branch>,
    redo: Arc<Branch>,
    grouping: Grouping,
}

pub(super) struct AcceptedEdit<'a> {
    pub changes: &'a ChangeSet,
    pub inverse: &'a ChangeSet,
    pub start_selection: &'a EditorSelection,
    pub inverse_effects: Vec<StateEffect>,
}

impl AcceptedEdit<'_> {
    fn has_event(&self) -> bool {
        !self.changes.is_empty() || !self.inverse_effects.is_empty()
    }
}

pub(super) struct RecordOptions<'a> {
    pub explicit_selection: bool,
    pub metadata: UpdateMetadata<'a>,
    pub min_depth: usize,
    pub new_group_delay: u64,
}

impl Journal {
    pub fn from_branches(undo: Branch, redo: Branch) -> Self {
        Self {
            undo: Arc::new(undo),
            redo: Arc::new(redo),
            grouping: Grouping::default(),
        }
    }

    pub fn branch(&self, redo: bool) -> &Branch {
        if redo { &self.redo } else { &self.undo }
    }

    pub fn unchanged_from(&self, previous: &Self) -> bool {
        Arc::ptr_eq(&self.undo, &previous.undo)
            && Arc::ptr_eq(&self.redo, &previous.redo)
            && self.grouping == previous.grouping
    }

    pub fn record(
        &mut self,
        accepted: AcceptedEdit<'_>,
        options: RecordOptions<'_>,
        join: impl FnOnce(bool) -> Result<bool, EditError>,
    ) -> Result<(), EditError> {
        let RecordOptions {
            explicit_selection,
            metadata,
            min_depth,
            new_group_delay,
        } = options;
        let mut grouping = self.grouping.clone();
        if metadata.isolate_before() {
            grouping.isolate();
        }
        let before = accepted.start_selection;
        if accepted.has_event() {
            let mut edit = Edit::new(
                accepted.inverse.clone(),
                before.clone(),
                accepted.inverse_effects,
            );
            let mut replace = false;
            if let Some(previous) = self.undo.entries.back()
                && grouping.joins_edit(
                    previous,
                    accepted.changes,
                    metadata,
                    new_group_delay,
                    join,
                )?
            {
                let previous = &previous.edit;
                let changes = previous.changes.as_ref().expect("joinable change");
                edit.changes = Some(accepted.inverse.compose(changes)?);
                edit.effects = EffectMapping::Full(changes).map_effects(&edit.effects);
                edit.effects.extend(previous.effects.iter().cloned());
                edit.selection.clone_from(&previous.selection);
                edit.older_mapping.clone_from(&previous.older_mapping);
                replace = true;
            }
            Arc::make_mut(&mut self.undo).store(edit, replace, min_depth);
            if !self.redo.entries.is_empty() {
                self.redo = Arc::default();
            }
            grouping.record(metadata);
        } else if explicit_selection
            && !grouping.joins_selection(
                self.undo.selections_after().last(),
                before,
                metadata,
                new_group_delay,
            )
        {
            if self.undo.accepts_selection(before) {
                Arc::make_mut(&mut self.undo).push_selection(before);
            }
            grouping.record(metadata);
        }
        if metadata.isolate_after() {
            grouping.isolate();
        }
        self.grouping = grouping;
        Ok(())
    }

    pub fn map(
        &mut self,
        changes: &ChangeSet,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        let mut grouping = self.grouping.clone();
        if metadata.isolate_before() {
            grouping.isolate();
        }
        if !changes.is_empty() {
            let undo = BranchMapping::prepare(&self.undo, 0, changes.desc().clone())?;
            let redo = BranchMapping::prepare(&self.redo, 0, changes.desc().clone())?;
            undo.apply(&mut self.undo);
            redo.apply(&mut self.redo);
        }
        self.grouping = grouping;
        Ok(())
    }

    pub fn prepare_replay(
        &mut self,
        redo: bool,
        only_selection: bool,
        current: &EditorSelection,
    ) -> Result<Option<Replay<'_>>, EditError> {
        Ok(self
            .plan_replay(redo, only_selection, current)?
            .map(|plan| Replay {
                journal: self,
                plan,
            }))
    }

    pub fn plan_replay(
        &self,
        redo: bool,
        only_selection: bool,
        current: &EditorSelection,
    ) -> Result<Option<ReplayPlan>, EditError> {
        let source = self.branch(redo);
        let Some(entry) = source.entries.back() else {
            return Ok(None);
        };
        let reverse_selection = entry.reverse_selection(current)?;
        let pop = if only_selection && !entry.selections_after().is_empty() {
            ReplayPop::Selection
        } else if entry.edit.changes.is_some() {
            let rest = entry
                .edit
                .older_mapping
                .as_ref()
                .map(|map| BranchMapping::prepare(source, 1, map.clone()))
                .transpose()?;
            ReplayPop::Edit(rest)
        } else {
            return Ok(None);
        };
        Ok(Some(ReplayPlan {
            redo,
            pop,
            reverse_selection,
        }))
    }

    fn replay_branches(&mut self, redo: bool) -> (&mut Arc<Branch>, &mut Arc<Branch>) {
        if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        }
    }

    pub fn commit_replay(
        &mut self,
        replay: &ReplayStep,
        accepted: AcceptedEdit<'_>,
        min_depth: usize,
    ) {
        let (source, target) = self.replay_branches(replay.redo);
        source.clone_from(&replay.remaining);
        store_reverse(
            target,
            replay.reverse_selection.clone(),
            accepted,
            min_depth,
        );
        self.grouping.reset();
    }
}

pub(super) enum ReplayRequest<'a> {
    Selection(&'a EditorSelection),
    Edit(&'a Edit),
}

enum ReplayPop {
    Selection,
    Edit(Option<BranchMapping>),
}

impl ReplayPop {
    fn apply(self, source: &mut Arc<Branch>) {
        match self {
            Self::Selection => {
                Arc::make_mut(source).selections_after_mut().pop();
            }
            Self::Edit(rest) => {
                Arc::make_mut(source).entries.pop_back();
                if let Some(rest) = rest {
                    rest.apply(source);
                }
            }
        }
    }
}

pub(super) struct ReplayPlan {
    redo: bool,
    pop: ReplayPop,
    reverse_selection: EditorSelection,
}

/// Immutable, source-side replay data. The caller must bind it to the source.
pub(super) struct ReplayStep {
    redo: bool,
    remaining: Arc<Branch>,
    reverse_selection: EditorSelection,
}

impl ReplayPlan {
    pub fn request<'a>(&self, journal: &'a Journal) -> ReplayRequest<'a> {
        let source = journal.branch(self.redo);
        match self.pop {
            ReplayPop::Selection => ReplayRequest::Selection(
                source
                    .selections_after()
                    .last()
                    .expect("prepared selection"),
            ),
            ReplayPop::Edit(_) => {
                ReplayRequest::Edit(&source.entries.back().expect("prepared edit").edit)
            }
        }
    }

    pub fn into_step(self, journal: &Journal) -> ReplayStep {
        let mut remaining = if self.redo {
            &journal.redo
        } else {
            &journal.undo
        }
        .clone();
        self.pop.apply(&mut remaining);
        ReplayStep {
            redo: self.redo,
            remaining,
            reverse_selection: self.reverse_selection,
        }
    }
}

/// A driver replay borrows its journal so its pop cannot commit elsewhere.
pub(super) struct Replay<'a> {
    journal: &'a mut Journal,
    plan: ReplayPlan,
}

impl Replay<'_> {
    pub fn request(&self) -> ReplayRequest<'_> {
        self.plan.request(self.journal)
    }

    pub fn commit(self, accepted: AcceptedEdit<'_>, min_depth: usize) {
        let (source, target) = self.journal.replay_branches(self.plan.redo);
        self.plan.pop.apply(source);
        store_reverse(target, self.plan.reverse_selection, accepted, min_depth);
        self.journal.grouping.reset();
    }
}

fn store_reverse(
    target: &mut Arc<Branch>,
    selection: EditorSelection,
    accepted: AcceptedEdit<'_>,
    min_depth: usize,
) {
    if accepted.has_event() {
        Arc::make_mut(target).store(
            Edit::new(
                accepted.inverse.clone(),
                selection,
                accepted.inverse_effects,
            ),
            false,
            min_depth,
        );
    } else if target.accepts_selection(accepted.start_selection) {
        Arc::make_mut(target).push_selection(accepted.start_selection);
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Branch {
    pub entries: VecDeque<Entry>,
}

impl Branch {
    pub fn depth(&self) -> usize {
        self.entries.len()
            - usize::from(
                self.entries
                    .front()
                    .is_some_and(|e| e.edit.changes.is_none()),
            )
    }

    fn store(&mut self, edit: Edit, replace: bool, min_depth: usize) {
        if replace {
            self.entries.pop_back();
        }
        // The pinned threshold counts a selection-only base, even if empty.
        let excess = self.entries.len().saturating_sub(min_depth);
        if excess >= PRUNE_MARGIN {
            self.entries.drain(..excess - 1);
        }
        self.entries.push_back(Entry::new(edit, Vec::new()));
    }

    pub fn selections_after(&self) -> &[EditorSelection] {
        self.entries.back().map_or(&[], Entry::selections_after)
    }

    fn selections_after_mut(&mut self) -> &mut Vec<EditorSelection> {
        if self.entries.is_empty() {
            self.entries
                .push_back(Entry::new(Edit::default(), Vec::new()));
        }
        let last = self.entries.back_mut().expect("selection entry");
        Arc::make_mut(last.selections_after.get_or_insert_with(Arc::default))
    }

    fn accepts_selection(&self, selection: &EditorSelection) -> bool {
        !self
            .selections_after()
            .last()
            .is_some_and(|previous| previous.equals(selection, false))
    }

    fn push_selection(&mut self, selection: &EditorSelection) {
        let selections = self.selections_after_mut();
        // The pinned limit applies to the previous selections, before pushing.
        selections.drain(..selections.len().saturating_sub(MAX_SELECTIONS_PER_EVENT));
        selections.push(selection.clone());
    }
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub edit: Arc<Edit>,
    // Separate from the edit so a selection-only update shares its delta.
    selections_after: Selections,
}

#[derive(Debug, Default)]
pub(super) struct Edit {
    // Foreign histories can contain selection-only entries above other entries.
    // None and Some(empty set) are different in the upstream depth/pop rules.
    pub changes: Option<ChangeSet>,
    pub effects: Vec<StateEffect>,
    /// Selection in the document after replay.
    pub selection: Option<EditorSelection>,
    /// Remap older entries after replaying this one. Unit offsets need no
    /// geometry from the intermediate document and retain no extra text.
    pub older_mapping: Option<ChangeDesc>,
}

impl Edit {
    fn new(changes: ChangeSet, selection: EditorSelection, effects: Vec<StateEffect>) -> Self {
        Self {
            changes: Some(changes),
            effects,
            selection: Some(selection),
            older_mapping: None,
        }
    }
}

impl Entry {
    pub fn new(edit: Edit, selections_after: Vec<EditorSelection>) -> Self {
        Self {
            edit: Arc::new(edit),
            selections_after: (!selections_after.is_empty()).then(|| Arc::new(selections_after)),
        }
    }

    pub fn selections_after(&self) -> &[EditorSelection] {
        selection_slice(&self.selections_after)
    }

    fn reverse_selection(&self, current: &EditorSelection) -> Result<EditorSelection, EditError> {
        if let Some(selection) = self.selections_after().first() {
            return Ok(selection.clone());
        }
        let Some(sel) = self.edit.selection.as_ref() else {
            return Ok(current.clone());
        };
        let changes = self
            .edit
            .changes
            .as_ref()
            .ok_or(EditError::InvalidSelection)?;
        sel.map_desc(&changes.desc().inverted(), Assoc::After)
    }

    fn map(
        &self,
        over: &ChangeDesc,
        carried: Vec<EditorSelection>,
    ) -> Result<(Edit, Vec<EditorSelection>), EditError> {
        let edit = &self.edit;
        let stored = edit.changes.as_ref().ok_or(EditError::MismatchedLength)?;
        let changes = stored.map_desc(over, false)?;
        let after_replay = over.map(stored.desc(), true)?;
        // mapEvent calls startSelection.map. A foreign entry without it can
        // replay directly, but the pin cannot map that edit.
        let selection = edit
            .selection
            .as_ref()
            .ok_or(EditError::InvalidSelection)?
            .map_desc(&after_replay, Assoc::Before)?;
        let selections_after = map_selections(self.selections_after(), over, carried)?;
        let older_mapping = match &edit.older_mapping {
            Some(previous) => previous.compose(&after_replay)?,
            None => after_replay,
        };
        Ok((
            Edit {
                changes: Some(changes),
                effects: StateEffect::map_all(&edit.effects, over),
                selection: Some(selection),
                older_mapping: Some(older_mapping),
            },
            selections_after,
        ))
    }
}

fn selection_slice(selections: &Selections) -> &[EditorSelection] {
    selections.as_deref().map(Vec::as_slice).unwrap_or_default()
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
    fn prepare(branch: &Branch, skip: usize, map: ChangeDesc) -> Result<Self, EditError> {
        let mut map = Some(map);
        let mut carried = Vec::new();
        for (index, entry) in branch.entries.iter().enumerate().rev().skip(skip) {
            if entry.edit.changes.is_none() {
                if !entry.selections_after().is_empty() {
                    carried = map_selections(
                        entry.selections_after(),
                        map.as_ref().ok_or(EditError::MismatchedLength)?,
                        carried,
                    )?;
                }
                // A mapped selection-only entry has no mapping for older edits.
                map = None;
                continue;
            }
            let (edit, selections_after) =
                entry.map(map.as_ref().ok_or(EditError::MismatchedLength)?, carried)?;
            if edit.changes.as_ref().is_some_and(|c| !c.is_empty()) || !edit.effects.is_empty() {
                return Ok(Self::Top {
                    index,
                    entry: Entry::new(edit, selections_after),
                });
            }
            map = edit.older_mapping;
            carried = selections_after;
        }
        Ok(Self::Base(carried))
    }

    fn apply(self, branch: &mut Arc<Branch>) {
        match self {
            Self::Top { index, entry } => {
                let branch = Arc::make_mut(branch);
                branch.entries.truncate(index + 1);
                branch.entries[index] = entry;
            }
            Self::Base(selections) => {
                // There is no change to an already empty branch.
                if !branch.entries.is_empty() || !selections.is_empty() {
                    let branch = Arc::make_mut(branch);
                    branch.entries.clear();
                    if !selections.is_empty() {
                        branch
                            .entries
                            .push_back(Entry::new(Edit::default(), selections));
                    }
                }
            }
        }
    }
}
