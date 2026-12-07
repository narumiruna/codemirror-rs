use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Annotation, AnnotationType, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, PreparedTransaction, RangeEdit,
        TransactionPlan,
    },
};

use super::{
    SectionRank,
    ranking::utf16::{Completion, CompletionSection},
    snippet::Snippet,
};

type Apply = dyn for<'a> Fn(
        &'a EditorState,
        &PickedCompletion,
        Range<usize>,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError>
    + Send
    + Sync;

/// A trusted function-valued completion action. Its allocation is its identity
/// during deduplication. The callback prepares its own transaction and annotations.
#[derive(Clone)]
pub struct CompletionApply(Arc<Apply>);

impl CompletionApply {
    pub fn new(
        apply: impl for<'a> Fn(
            &'a EditorState,
            &PickedCompletion,
            Range<usize>,
        ) -> Result<Option<PreparedTransaction<'a>>, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(apply))
    }
}
impl PartialEq for CompletionApply {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for CompletionApply {}
impl std::fmt::Debug for CompletionApply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CompletionApply")
    }
}

/// The exact UTF-16 metadata from an accepted completion. This owns the
/// pick so filters and transactions can read it after the source data is gone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PickedCompletion {
    pub label: Vec<u16>,
    pub display_label: Option<Vec<u16>>,
    pub sort_text: Option<Vec<u16>>,
    pub detail: Option<Vec<u16>>,
    pub kind: Option<Vec<u16>>,
    pub info: Option<Vec<u16>>,
    /// Interpret info as inert Markdown instead of plain text when rendering.
    pub info_markdown: bool,
    /// The original `apply` string, including an explicit empty value.
    pub insert: Option<Vec<u16>>,
    pub apply: Option<CompletionApply>,
    /// A native action for hosts that support snippet picks. It does not affect ranking.
    pub snippet: Option<Arc<Snippet>>,
    /// Raw UTF-16 commit keys. `None` inherits the result's keys; `Some`
    /// overrides them, even when empty. Only single-unit entries can match.
    /// This does not affect ranking.
    pub commit_characters: Option<Vec<Vec<u16>>>,
    pub boost: Option<i32>,
    pub section: Option<(Vec<u16>, SectionRank)>,
}

impl From<&Completion<'_>> for PickedCompletion {
    fn from(item: &Completion<'_>) -> Self {
        Self {
            label: item.label.to_vec(),
            display_label: item.display_label.map(<[u16]>::to_vec),
            sort_text: item.sort_text.map(<[u16]>::to_vec),
            detail: item.detail.map(<[u16]>::to_vec),
            kind: item.kind.map(<[u16]>::to_vec),
            info: item.info.map(<[u16]>::to_vec),
            info_markdown: item.info_markdown,
            insert: item.insert.map(<[u16]>::to_vec),
            apply: item.apply.cloned(),
            snippet: item.snippet.cloned(),
            commit_characters: item.commit_characters.map(<[Vec<u16>]>::to_vec),
            boost: item.boost,
            section: item
                .section
                .map(|section| (section.name.to_vec(), section.rank)),
        }
    }
}

impl PickedCompletion {
    /// Borrow the completion's data for ranking or string application.
    pub fn as_completion(&self) -> Completion<'_> {
        Completion {
            label: &self.label,
            display_label: self.display_label.as_deref(),
            sort_text: self.sort_text.as_deref(),
            detail: self.detail.as_deref(),
            kind: self.kind.as_deref(),
            info: self.info.as_deref(),
            info_markdown: self.info_markdown,
            insert: self.insert.as_deref(),
            apply: self.apply.as_ref(),
            snippet: self.snippet.as_ref(),
            commit_characters: self.commit_characters.as_deref(),
            boost: self.boost,
            section: self
                .section
                .as_ref()
                .map(|(name, rank)| CompletionSection { name, rank: *rank }),
        }
    }
}

/// Annotation attached before filters run for a user pick, not for a direct
/// call to [`insert_completion_text`].
pub fn picked_completion() -> &'static AnnotationType<PickedCompletion> {
    static KEY: LazyLock<AnnotationType<PickedCompletion>> = LazyLock::new(AnnotationType::new);
    &KEY
}

/// Apply the row's callback, snippet, nonempty insertion, or label, in that
/// order. A callback owns its annotations. Like keyboard accept,
/// return `None` on a read-only state. The caller supplies the current source
/// range and checks any session eligibility. No session is created or updated.
/// The returned candidate is bound to `state` and has passed its filters.
pub fn apply_completion<'a>(
    state: &'a EditorState,
    source: Range<usize>,
    item: &Completion<'_>,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    apply_shared_completion(state, source, &Arc::new(item.into()))
}

/// Like [`apply_completion`], but preserve an owned option's original metadata
/// (such as its commit-key override) in the pick annotation seen by hooks.
pub fn apply_picked_completion<'a>(
    state: &'a EditorState,
    source: Range<usize>,
    item: &PickedCompletion,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    apply_shared_completion(state, source, &Arc::new(item.clone()))
}

/// Apply a shared source option. Stock string and snippet actions attach the
/// original allocation to the transaction. A custom action owns its annotations.
pub fn apply_shared_completion<'a>(
    state: &'a EditorState,
    source: Range<usize>,
    item: &Arc<PickedCompletion>,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    apply_completion_with_annotations(state, source, item, &[])
}

pub(super) fn apply_completion_with_annotations<'a>(
    state: &'a EditorState,
    source: Range<usize>,
    item: &Arc<PickedCompletion>,
    annotations: &[Annotation],
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    if let Some(apply) = &item.apply {
        return (apply.0)(state, item, source);
    }
    if let Some(snippet) = &item.snippet {
        let indent = codemirror_language::utf16::IndentContext::new(state, Default::default())?;
        return super::snippet::utf16::apply_snippet_completion_with_annotations(
            state,
            snippet,
            source,
            &indent.indent_string(indent.unit()),
            item,
            annotations,
        );
    }
    let insert = item
        .insert
        .as_deref()
        .filter(|text| !text.is_empty())
        .unwrap_or(&item.label);
    let mut plan = insert_completion_text(state, source, insert)?;
    plan.annotations
        .push(picked_completion().of_arc(item.clone()));
    plan.annotations.extend_from_slice(annotations);
    state.prepare_transaction(&[plan.as_spec()]).map(Some)
}

/// Build the pinned `insertCompletionText` spec from an in-bounds UTF-16
/// source range. Rebase it from the start of each selection range. For a
/// nonempty source, skip other ranges whose rebased text differs when rendered
/// with the state's line separator. When the source ends at the start of the
/// main selection, extend each applicable replacement through that selection.
/// Parse the insertion with the state's separator. New carets have no association.
///
/// This helper does not check read-only or run hooks. To run hooks, pass
/// [`TransactionPlan::as_spec`] to [`EditorState::prepare_transaction`].
/// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds source
/// range, or an out-of-bounds replacement at an otherwise matching range.
pub fn insert_completion_text(
    state: &EditorState,
    source: Range<usize>,
    insert: &[u16],
) -> Result<TransactionPlan, EditError> {
    let length = state.text().len();
    if source.start > source.end || source.end > length {
        return Err(EditError::InvalidRange);
    }
    let selection = state.selection();
    let main_from = selection.main().from();
    let insert = state.to_text(insert)?;
    let query = (!source.is_empty() && selection.ranges().len() > 1)
        .then(|| state.slice_doc(source.clone()))
        .transpose()?;
    // Text length is bounded by isize::MAX / 2. The rebased endpoints can
    // be negative or past EOF, but fit in isize.
    let from_offset = source.start as isize - main_from as isize;
    let to_offset = source.end as isize - main_from as isize;
    let clip = |pos| usize::try_from(pos).unwrap_or(0).min(length);
    let mut plan = state
        .change_by_range(|range| {
            let from = range.from() as isize + from_offset;
            let to = range.from() as isize + to_offset;
            // The pin clips to compare the text, but checks the original endpoints
            // when it builds an edit. Zero-width sources do not compare text.
            if range.from() != main_from
                && let Some(query) = &query
                && state.slice_doc(clip(from)..clip(to))? != *query
            {
                return Ok(RangeEdit {
                    changes: ChangeSet::of(length, [])?,
                    selection: range,
                    effects: Vec::new(),
                });
            }
            let checked = |pos| usize::try_from(pos).map_err(|_| EditError::InvalidRange);
            let from = checked(from)?;
            let to = if source.end == main_from {
                range.to()
            } else {
                checked(to)?
            };
            let changes = ChangeSet::of(length, [Change::new(from..to, insert.clone())])?;
            Ok(RangeEdit {
                changes,
                selection: EditorSelection::cursor(from + insert.len(), None, None, None),
                effects: Vec::new(),
            })
        })?
        .into_plan();
    plan.scroll_into_view = true;
    plan.annotations
        .push(Transaction::user_event_annotation().of("input.complete".to_owned()));
    Ok(plan)
}
