use std::{cmp::Ordering, collections::HashMap, num::NonZeroUsize, ops::Range, sync::Arc};

use codemirror_state::{
    Annotation, EditError,
    utf16::{EditorState, PreparedTransaction, SnapshotIdentity},
};

use super::{
    MatchMode,
    apply_utf16::{PickedCompletion, apply_completion_with_annotations},
    ranking::utf16::{Completion, CompletionResult, rank_completions_in_state_with_matches_by},
    snippet::{Snippet, utf16::apply_snippet_completion_with_annotations},
};

/// The native action to prepare for an eligible ready-list row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CompletionAction {
    /// Apply the row's configured action, insertion, or label.
    Text,
    /// Use a parsed template instead of the row's string insertion.
    Snippet {
        snippet: Snippet,
        /// The host's indent unit for this snapshot, in UTF-16 units.
        indent_unit: Vec<u16>,
    },
}

/// One source's ready completions for the current snapshot.
#[derive(Clone, Debug)]
pub struct ReadyCompletionResult<'a> {
    /// Replacement range in document UTF-16 units.
    pub range: Range<usize>,
    /// Reuse the same item allocation to preserve its identity across publications.
    pub options: &'a [Arc<PickedCompletion>],
    /// Match against the source range when true. Otherwise skip matching.
    pub filter: bool,
    /// Fallback commit keys in UTF-16. Only single-unit entries can match.
    pub commit_characters: &'a [Vec<u16>],
}

/// A ranked row in one publication. Clone its `Arc` to keep a handle for a pick.
#[derive(Clone, Debug)]
pub struct CompletionRow {
    pub item: Arc<PickedCompletion>,
    pub range: Range<usize>,
    /// Match ranges in the label, in UTF-16 units.
    pub match_ranges: Vec<Range<usize>>,
    pub score: i64,
    /// Effective commit keys for this item from its ranked source.
    pub commit_characters: Vec<Vec<u16>>,
}

/// A synchronous completion list for host-supplied ready results. The host
/// owns source execution, result lifetimes across edits, and interaction timing.
#[derive(Clone)]
pub struct CompletionSession {
    pub(super) select_on_open: bool,
    pub(super) render_limit: NonZeroUsize,
    ready: Option<Ready>,
}

/// Identity of one ranked option array. Mapping ranges or changing the
/// selected row does not replace the array.
#[derive(Clone, Debug)]
pub struct PublishedOptions(pub(super) Arc<[Arc<PickedCompletion>]>);
impl PartialEq for PublishedOptions {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PublishedOptions {}

#[derive(Clone)]
struct Ready {
    publication: PublishedOptions,
    snapshot: SnapshotIdentity,
    rows: Arc<[Arc<CompletionRow>]>,
    selected: Option<usize>,
    window: Range<usize>,
}

impl CompletionSession {
    pub fn new(select_on_open: bool) -> Self {
        Self {
            select_on_open,
            render_limit: NonZeroUsize::new(100).unwrap(),
            ready: None,
        }
    }

    /// Replace the list with the ranked results in source order. Use the
    /// supplied comparator for ties, as in [`super::utf16::rank_completions_in_state_by`].
    /// Keep a non-default selection only if the same item is ranked again.
    /// Empty ranks or an invalid range close the list. This checks the range
    /// of every result, including unfiltered results, before ranking.
    pub fn publish(
        &mut self,
        state: &EditorState,
        results: &[ReadyCompletionResult<'_>],
        mode: MatchMode,
        compare: impl FnMut(&Completion<'_>, &Completion<'_>) -> Ordering,
    ) -> Result<(), EditError> {
        self.publish_with_matches(state, results, mode, |_, _, _| None, compare)
    }

    /// Publish with caller-supplied visible-label highlights. See
    /// [`rank_completions_in_state_with_matches_by`] for callback timing and
    /// range rules. The callback sees the original owned completion item.
    pub fn publish_with_matches(
        &mut self,
        state: &EditorState,
        results: &[ReadyCompletionResult<'_>],
        mode: MatchMode,
        get_match: impl FnMut(
            usize,
            &PickedCompletion,
            Option<&[Range<usize>]>,
        ) -> Option<Vec<Range<usize>>>,
        compare: impl FnMut(&Completion<'_>, &Completion<'_>) -> Ordering,
    ) -> Result<(), EditError> {
        let rows = project(state, results, mode, get_match, compare, |_| {});
        self.set_rows(state, rows, false).map(|_| ())
    }

    // A disabled list can retain its rows while the remaining providers run.
    pub(super) fn set_rows(
        &mut self,
        state: &EditorState,
        rows: Result<Vec<Arc<CompletionRow>>, EditError>,
        retain_empty: bool,
    ) -> Result<bool, EditError> {
        let default = self.select_on_open.then_some(0);
        let previous = self.ready.take();
        let rows = rows?;
        if rows.is_empty() {
            if retain_empty {
                self.ready = previous;
            }
            Ok(false)
        } else {
            let kept = previous.as_ref().and_then(|ready| {
                let at = ready.selected.filter(|&at| Some(at) != default)?;
                let item = &ready.rows[at].item;
                rows.iter().position(|row| Arc::ptr_eq(item, &row.item))
            });
            self.ready = Some(Ready {
                publication: PublishedOptions(rows.iter().map(|row| row.item.clone()).collect()),
                snapshot: state.snapshot_identity(),
                window: super::session::window_around(
                    rows.len(),
                    kept.or(default),
                    self.render_limit,
                ),
                rows: rows.into(),
                selected: kept.or(default),
            });
            Ok(true)
        }
    }

    pub(super) fn bind_snapshot(&mut self, state: &EditorState) {
        if let Some(ready) = &mut self.ready {
            ready.snapshot = state.snapshot_identity();
        }
    }

    pub(super) fn rebind(
        &mut self,
        state: &EditorState,
        ranges: Vec<Range<usize>>,
        renew_handles: bool,
    ) {
        let ready = self.ready.as_mut().expect("rows to rebind");
        assert_eq!(ready.rows.len(), ranges.len());
        ready.snapshot = state.snapshot_identity();
        if !renew_handles
            && ready
                .rows
                .iter()
                .zip(&ranges)
                .all(|(row, range)| row.range == *range)
        {
            return;
        }
        for (row, range) in Arc::make_mut(&mut ready.rows).iter_mut().zip(ranges) {
            if renew_handles || row.range != range {
                Arc::make_mut(row).range = range;
            }
        }
    }

    /// Dismiss the list and invalidate its row handles.
    pub fn close(&mut self) -> bool {
        self.ready.take().is_some()
    }

    /// Whether the list was published for this exact snapshot.
    pub fn is_open_for(&self, state: &EditorState) -> bool {
        self.ready
            .as_ref()
            .is_some_and(|ready| ready.snapshot.matches(state))
    }

    pub fn rows(&self) -> &[Arc<CompletionRow>] {
        self.ready.as_ref().map_or(&[], |ready| &ready.rows)
    }

    pub(super) fn publication(&self) -> Option<&PublishedOptions> {
        self.ready.as_ref().map(|r| &r.publication)
    }

    pub(super) fn render_window(&self) -> Range<usize> {
        self.ready
            .as_ref()
            .map_or(0..0, |ready| ready.window.clone())
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.ready.as_ref()?.selected
    }

    /// Choose one row or clear the selection. Decline an invalid index or a
    /// closed list. This does not change the editor state or pick a row.
    pub fn set_selected_index(&mut self, index: Option<usize>) -> bool {
        let Some(ready) = &mut self.ready else {
            return false;
        };
        if index.is_some_and(|index| index >= ready.rows.len()) {
            return false;
        }
        if index.is_some_and(|i| !ready.window.contains(&i)) {
            ready.window =
                super::session::window_around(ready.rows.len(), index, self.render_limit);
        }
        ready.selected = index;
        true
    }

    /// Step one row with wraparound. With no selection, move to the first
    /// row when forward, or the last row when backward.
    pub fn move_selection(&mut self, forward: bool) -> bool {
        self.move_by(forward, None)
    }

    /// Step by a page and stop at the ends. With no selection, use the first
    /// row when forward or the last row when backward. Pass the whole number
    /// of first-row heights that fit in the list, or `None` if it is not mounted.
    pub fn move_selection_page(&mut self, forward: bool, visible_rows: Option<usize>) -> bool {
        self.move_by(
            forward,
            Some(visible_rows.map_or(1, |n| n.saturating_sub(1).max(2))),
        )
    }

    fn move_by(&mut self, forward: bool, page_step: Option<usize>) -> bool {
        let Some(at) = self.selection_after_move(forward, page_step) else {
            return false;
        };
        self.set_selected_index(Some(at))
    }

    /// The row reached by a move, without changing the dialog. A page step is
    /// already measured in options; a missing step moves one and wraps.
    pub fn selection_after_move(&self, forward: bool, page_step: Option<usize>) -> Option<usize> {
        let ready = self.ready.as_ref()?;
        let last = ready.rows.len() - 1;
        let step = page_step.unwrap_or(1);
        Some(match (ready.selected, forward) {
            (Some(at), true) if page_step.is_some() => at.saturating_add(step).min(last),
            (Some(at), false) if page_step.is_some() => at.saturating_sub(step),
            (Some(at), true) if at < last => at + 1,
            (Some(at), false) if at > 0 => at - 1,
            (_, true) => 0,
            (_, false) => last,
        })
    }

    /// Prepare a filtered string pick only for a row from this publication
    /// and the same editor snapshot. A read-only state cannot accept a pick.
    /// This does not apply the edit or close the list. After accepting the
    /// transaction, close the list or publish results for the new snapshot.
    pub fn accept<'a>(
        &self,
        state: &'a EditorState,
        row: &CompletionRow,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        self.accept_with_action(state, row, &[], |_| Ok(CompletionAction::Text))
    }

    /// Like [`Self::accept`], but resolve a native action for the current row.
    /// Call `resolve` only after checking the snapshot, row identity, and
    /// read-only state. The session does not store the action, and the action
    /// does not affect ranking or deduplication. String and snippet actions
    /// attach the picked metadata and caller annotations before filters. A
    /// function-valued apply callback supplies its own transaction metadata.
    pub fn accept_with_action<'a>(
        &self,
        state: &'a EditorState,
        row: &CompletionRow,
        annotations: &[Annotation],
        resolve: impl FnOnce(&CompletionRow) -> Result<CompletionAction, EditError>,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        if !self.ready.as_ref().is_some_and(|ready| {
            ready.snapshot.matches(state)
                && ready
                    .rows
                    .iter()
                    .any(|current| std::ptr::eq(current.as_ref(), row))
        }) || state.read_only()
        {
            return Ok(None);
        }
        prepare_action(state, row, row.range.clone(), annotations, resolve(row)?)
    }

    /// Prepare a commit-character pick for the selected row in this exact
    /// snapshot. Like the pinned keydown listener, this checks the character
    /// list, not the Enter command's interaction delay or read-only policy.
    pub fn accept_commit_character<'a>(
        &self,
        state: &'a EditorState,
        character: u16,
        annotations: &[Annotation],
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        let Some(ready) = self.ready.as_ref().filter(|r| r.snapshot.matches(state)) else {
            return Ok(None);
        };
        let Some(row) = ready.selected.map(|index| &ready.rows[index]) else {
            return Ok(None);
        };
        if !row
            .commit_characters
            .iter()
            .any(|key| key.as_slice() == [character])
        {
            return Ok(None);
        }
        prepare_action(
            state,
            row,
            row.range.clone(),
            annotations,
            CompletionAction::Text,
        )
    }

    pub fn accept_selected<'a>(
        &self,
        state: &'a EditorState,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        self.accept_selected_with_annotations(state, &[])
    }

    /// Like [`Self::accept_selected`], with metadata (for example, a host
    /// clock timestamp) present before the transaction hooks run.
    pub fn accept_selected_with_annotations<'a>(
        &self,
        state: &'a EditorState,
        annotations: &[Annotation],
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        let Some(at) = self.selected_index() else {
            return Ok(None);
        };
        self.accept_with_action(state, &self.rows()[at], annotations, |_| {
            Ok(CompletionAction::Text)
        })
    }
}

pub(super) fn prepare_action<'a>(
    state: &'a EditorState,
    row: &CompletionRow,
    range: Range<usize>,
    annotations: &[Annotation],
    action: CompletionAction,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    match action {
        CompletionAction::Text => {
            apply_completion_with_annotations(state, range, &row.item, annotations)
        }
        CompletionAction::Snippet {
            snippet,
            indent_unit,
        } => apply_snippet_completion_with_annotations(
            state,
            &snippet,
            range,
            &indent_unit,
            &row.item,
            annotations,
        ),
    }
}

pub(super) fn project(
    state: &EditorState,
    results: &[ReadyCompletionResult<'_>],
    mode: MatchMode,
    mut get_match: impl FnMut(
        usize,
        &PickedCompletion,
        Option<&[Range<usize>]>,
    ) -> Option<Vec<Range<usize>>>,
    compare: impl FnMut(&Completion<'_>, &Completion<'_>) -> Ordering,
    mut record_origin: impl FnMut(usize),
) -> Result<Vec<Arc<CompletionRow>>, EditError> {
    if results.iter().any(|result| {
        result.range.start > result.range.end || result.range.end > state.text().len()
    }) {
        return Err(EditError::InvalidRange);
    }
    let borrowed: Vec<Vec<_>> = results
        .iter()
        .map(|result| {
            result
                .options
                .iter()
                .map(|item| item.as_completion())
                .collect()
        })
        .collect();
    let mut owners = HashMap::new();
    let inputs: Vec<_> = results
        .iter()
        .zip(&borrowed)
        .enumerate()
        .map(|(index, (result, options))| {
            for (completion, item) in options.iter().zip(result.options) {
                owners.insert(
                    std::ptr::from_ref(completion),
                    (item, result.commit_characters, index),
                );
            }
            CompletionResult {
                range: result.range.clone(),
                options,
                filter: result.filter,
            }
        })
        .collect();
    let ranked = rank_completions_in_state_with_matches_by(
        state,
        &inputs,
        mode,
        |source, completion, found| {
            let (item, _, _) = owners[&std::ptr::from_ref(completion)];
            get_match(source, item, found)
        },
        compare,
    )?;
    Ok(ranked
        .into_iter()
        .map(|row| {
            let (item, fallback, origin) = owners[&std::ptr::from_ref(row.completion)];
            record_origin(origin);
            Arc::new(CompletionRow {
                item: item.clone(),
                range: row.range,
                match_ranges: row.match_ranges,
                score: row.score,
                commit_characters: item
                    .commit_characters
                    .as_deref()
                    .unwrap_or(fallback)
                    .to_vec(),
            })
        })
        .collect())
}
