//! Native diff, merge chunks, and headless merge views.
//!
//! Adapted from `@codemirror/merge` 6.13.0. See
//! `docs/licenses/codemirror-merge.txt` for the upstream MIT notice.
//!
//! [`diff_utf16`] and [`presentable_diff_utf16`] take literal UTF-16 code units
//! and return code-unit ranges. [`Utf16Chunk`] builds and updates chunks in
//! those coordinates with CodeMirror's virtual end positions. Use
//! [`Utf16MergeSession`] for accepted edits, checked reverts, and collapsed
//! unchanged ranges in two lossless editor states. Use
//! [`unified_merge_deleted_block_utf16`] for plaintext unified deletion rows or
//! [`Utf16UnifiedMergeDeletionState`] to also track large deletion gap expansion.
//! The byte-based [`Chunk`] and merge
//! sessions follow the document's recorded lines, preserve LF and CRLF endings,
//! and stop at real EOF.
//! The diff uses a bounded work budget and UTF-16 alignment in its main search.
//! Merge sessions join adjacent edit sections before adding 1,000 UTF-16 units
//! of context on each side. A recorded CRLF counts as one separator. A session
//! rebuilds from the full documents if a window would split a scalar or CRLF
//! separator, or cannot be grouped on paired lines. Disjoint diff windows can
//! use the same line as grouping context only when that line is unchanged by
//! the edits and has the same bytes and line endings on both sides.
//! During a windowed session update, newly built chunks stay separate from
//! retained chunks, even if they are adjacent. A retained chunk keeps its
//! relative change identity when its bounds move. Standalone chunk updates use
//! byte margins and line boundaries and can join such chunks. When a pure
//! insertion or deletion can move past a shared line ending, chunk grouping
//! uses the shifted change. Grouping also puts a two-sided change after its
//! shared leading LF or CRLF. If either change joins an earlier chunk, its
//! reported span keeps the original start when it is inside that chunk and
//! does not split CRLF. A changed blank line keeps its LF or
//! CRLF in the chunk even when upstream reports an empty range. Chunk display
//! joins gaps of up to two logical UTF-16 units. The built-in
//! chunk diff projects recorded CRLF to LF, including in mixed-ending text.
//! It maps the result back to the original bytes and uses the raw search if
//! any unchanged gap differs in bytes. Content CRLF counts as two units.
//! Raw string diffs and checked overrides receive the original bytes.
//! Chunk grouping and precision can differ from upstream.
//!
//! Unified merge exposes control metadata, commands, and plaintext deleted
//! block and gutter plans, not a rendered view. Use [`UnifiedMergeDeletionState`] to
//! track expansion of large deleted blocks per view without a transaction.
//! Expansion follows retained changes, not a byte position or chunk index.
//! Navigation sends a reversed scroll range covering the destination chunk.
//! In side-by-side merge, hosts can plan visible revert controls from viewport
//! endpoints and aligned block tops. [`MergeRevertControlState`] tracks reuse by
//! visible chunk index across measurements. Use [`MergeSpacer::map`] to carry
//! installed alignment spacers through byte edits before measuring again. Use
//! [`Utf16MergeSession::plan_alignment`] and [`MergeSpacer::map_utf16`] for
//! lossless panes. For fully measured wrapped lines, [`Utf16MergeSession::wrapped_layout`]
//! returns aligned text tops and one scroll offset for both panes. Use
//! [`Utf16UnifiedWidgets`] to carry deletion widget content across viewport
//! changes and accepted edits. Use [`Utf16DeletionHosts`] and [`Utf16RevertNodes`]
//! to build custom controls on first mount and route events at current anchors.

use std::{convert::Infallible, ops::Range, sync::Arc, time::Duration};

use crate::{ChangeDesc, ConfigurationError, EditError, Text};

mod alignment;
mod diff;
mod paint;
mod projection;
mod revert_controls;
mod session;
mod side_by_side;
pub mod stock;
mod update;
mod utf16_block;
mod utf16_chunk;
mod utf16_collapse;
mod utf16_context;
mod utf16_deleted;
mod utf16_gutter;
mod utf16_inline;
mod utf16_navigation;
mod utf16_pane_paint;
mod utf16_session;
mod utf16_unified;
mod wrapped;

pub use alignment::{MergePaneGeometry, MergeSpacer};
pub use diff::{
    Diff, DiffChange, DiffConfig, DiffOverride, InvalidDiffOverride, Utf16Diff, Utf16DiffChange,
    Utf16DiffOverride, Utf16DiffPolicy, diff, diff_utf16, presentable_diff, presentable_diff_utf16,
};
pub use paint::{
    MergeChangePaint, MergeChangeStyle, UNIFIED_DELETED_TEXT_RGBA, merge_change_paint,
    merge_change_style,
};
pub use projection::{CollapseConfig, MergeProjection, ProjectionRow};
pub use revert_controls::{Utf16MeasuredRevertControl, Utf16RevertControlId, Utf16RevertNodes};
pub use session::{
    InlineMergeChunk, InlineMergeDeletion, MergeChunks, MergeControl, MergeControlKind,
    MergeDeletedBlock, MergeDeletedGap, MergeDeletedLine, UnifiedMerge, UnifiedMergeConfig,
    UnifiedMergeDeletionState, UnifiedMergeGutterKind, UnifiedMergeGutterMarker, accept_chunk,
    get_chunks, get_original_doc, go_to_next_chunk, go_to_previous_chunk, inline_merge_chunk,
    original_doc_change_effect, reject_chunk, unified_merge_deleted_block,
    unified_merge_expanded_deleted_block, unified_merge_gutter, unified_merge_state,
    unified_merge_view, unified_merge_view_with_override, unified_merge_view_with_timeout,
};
pub use side_by_side::{
    MeasuredRevertControl, MergeRevertControlState, MergeView, MergeViewConfig, RevertControl,
    RevertControlUpdate,
};
pub use utf16_block::{Utf16UnifiedMergeBlockPaint, unified_merge_block_paint_utf16};
pub use utf16_chunk::{Utf16Chunk, Utf16ChunkChange};
pub use utf16_context::Utf16MergeContext;
pub use utf16_deleted::{
    Utf16DeletionAction, Utf16DeletionHosts, Utf16MergeDeletedBlock, Utf16MergeDeletedGap,
    Utf16MergeDeletedLine, Utf16MountedDeletion, Utf16UnifiedMergeDeletionState,
    Utf16UnifiedWidget, Utf16UnifiedWidgets, unified_merge_deleted_block_utf16,
    unified_merge_expanded_deleted_block_utf16,
};
pub use utf16_gutter::{
    Utf16MergeGutterBlock, Utf16MergeGutterBlockKind, Utf16MergeGutterGeometry,
    Utf16MergeGutterRow, Utf16UnifiedMergeGutterMarker, unified_merge_gutter_utf16,
    unified_merge_measured_gutter_utf16,
};
pub use utf16_inline::{Utf16InlineMergeChunk, Utf16InlineMergeDeletion, inline_merge_chunk_utf16};
pub use utf16_navigation::{go_to_next_chunk_utf16, go_to_previous_chunk_utf16};
pub use utf16_pane_paint::Utf16MergePanePaint;
pub use utf16_session::{Utf16MergeRevert, Utf16MergeSession};
pub use utf16_unified::{
    Utf16OriginalDocUpdate, Utf16UnifiedMerge, Utf16UnifiedMergeConfig, accept_chunk_utf16,
    configured_unified_merge_utf16, original_doc_change_effect_utf16, reject_chunk_utf16,
    uncollapse_unchanged_utf16, unified_merge_state_utf16, unified_merge_view_utf16,
    unified_merge_view_utf16_with_collapse, unified_merge_with_diff_policy_utf16,
    update_original_doc_utf16,
};
pub use wrapped::{
    Utf16WrapMeasurements, WrappedMergeAnchor, WrappedMergeLayout, WrappedMergePane,
    estimated_wrap_heights,
};

#[derive(Clone, Debug, Default)]
struct SessionDiff {
    timeout: Duration,
    diff_override: Option<DiffOverride>,
}

/// One of the documents in a comparison.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    A,
    B,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// A group of changes that covers one or more lines on at least one side.
///
/// Ranges start on line boundaries. They include the last line ending when it
/// exists, keep CRLF together, and never extend beyond the end of the document.
/// An empty range represents an insertion point.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chunk {
    a: Range<usize>,
    b: Range<usize>,
    changes: Arc<Vec<DiffChange>>,
    precise: bool,
    // A changed terminal empty line has a start but no bytes of its own.
    terminal_line: Option<Side>,
}

impl Chunk {
    /// The line range in the requested document.
    pub fn range(&self, side: Side) -> Range<usize> {
        match side {
            Side::A => self.a.clone(),
            Side::B => self.b.clone(),
        }
    }

    // End of the last changed line, without its LF or CRLF. A terminal
    // empty line counts if the last change ends there and the peer change
    // ends inside a line. In that case upstream uses a virtual final LF.
    fn content_end(&self, text: &Text, peer: &Text, side: Side) -> usize {
        let range = self.range(side);
        if range.is_empty() {
            return range.end;
        }
        if range.end == text.len()
            && let Some(last) = self.changes.last()
        {
            let (end_a, end_b) = (self.a.start + last.a.end, self.b.start + last.b.end);
            let (end, peer_end) = match side {
                Side::A => (end_a, end_b),
                Side::B => (end_b, end_a),
            };
            if end == range.end
                && text
                    .line_at(end)
                    .is_some_and(|line| line.range.start == end)
                && peer
                    .line_at(peer_end)
                    .is_some_and(|line| line.range.start != peer_end)
            {
                return end;
            }
        }
        text.line_at(range.end - 1)
            .map_or(range.end, |line| line.range.end)
    }

    /// Changes relative to the two starts of this chunk. A two-sided change
    /// can include a shared leading LF or CRLF inside the chunk.
    pub fn changes(&self) -> &[DiffChange] {
        &self.changes
    }

    /// Return whether these chunks share the same relative change list.
    /// An incremental update can retain the list even if the chunk moves or
    /// changes index. A rebuilt or joined chunk has a different list, even if
    /// its values compare equal. Cloning a chunk preserves the list.
    ///
    /// Use this to carry host state such as deletion-widget expansion across
    /// updates. Use the current chunk for byte positions and actions.
    pub fn shares_changes_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.changes, &other.changes)
    }

    /// Changes in document coordinates.
    pub fn absolute_changes(&self) -> impl Iterator<Item = DiffChange> + '_ {
        self.changes.iter().map(|ch| DiffChange {
            a: offset(&ch.a, self.a.start),
            b: offset(&ch.b, self.b.start),
        })
    }

    /// False if this chunk was built using a coarse diff.
    pub fn precise(&self) -> bool {
        self.precise
    }

    /// Build display chunks with the default diff settings. The display rules
    /// count a recorded CRLF separator as one UTF-16 unit. Built-in search
    /// projects recorded CRLF to LF regardless of the window size.
    /// It maps the result to original byte coordinates and keeps it only if
    /// the bytes outside the changes still match on both sides.
    pub fn build(a: &Text, b: &Text) -> Vec<Self> {
        Self::build_with_config(a, b, DiffConfig::default())
    }

    pub fn build_with_config(a: &Text, b: &Text, config: DiffConfig) -> Vec<Self> {
        Self::build_with_timeout(a, b, config, Duration::ZERO)
    }

    /// Build chunks as in [`Self::build`] with the advisory time limit of
    /// [`DiffConfig::diff_with_timeout`]. The scan-limit size cutoffs count a
    /// recorded CRLF separator in the search window as one UTF-16 unit.
    pub fn build_with_timeout(
        a: &Text,
        b: &Text,
        config: DiffConfig,
        timeout: Duration,
    ) -> Vec<Self> {
        build(a, b, config.presentable_chunk_diff(a, b, timeout))
    }

    /// Build chunks from the checked override and the native display and line
    /// rules. Return an error if the override returns invalid ranges.
    pub fn build_with_override(
        a: &Text,
        b: &Text,
        diff_override: &DiffOverride,
    ) -> Result<Vec<Self>, InvalidDiffOverride> {
        Ok(build(a, b, diff_override.presentable_chunk_diff(a, b)?))
    }

    /// Copy this chunk from the other document into `destination`. Return the
    /// new destination without changing either input.
    ///
    /// Use the same documents from which this chunk was built. Return
    /// [`EditError::InvalidRange`] if either range cannot be sliced. This does
    /// not detect edits that leave the old ranges valid.
    pub fn apply(&self, a: &Text, b: &Text, destination: Side) -> Result<Text, EditError> {
        let (source, source_range, target, target_range) = match destination {
            Side::A => (b, self.b.clone(), a, self.a.clone()),
            Side::B => (a, self.a.clone(), b, self.b.clone()),
        };
        let insert = source.slice(source_range).ok_or(EditError::InvalidRange)?;
        target.replace(target_range, insert)
    }

    /// Update the chunks after editing one side. Supply both current documents
    /// and a change description from the previous version of `edited`.
    ///
    /// Recompute areas around the edits and reuse chunks outside them. Without
    /// the previous text, windows use byte margins rounded to paired lines.
    /// The result can group changes differently from a full build. If the
    /// update ranges are inconsistent, rebuild from the current documents.
    pub fn update(
        chunks: &[Self],
        a: &Text,
        b: &Text,
        edited: Side,
        changes: &ChangeDesc,
        config: DiffConfig,
    ) -> Vec<Self> {
        Self::update_with_timeout(chunks, a, b, edited, changes, config, Duration::ZERO)
    }

    /// Update chunks as in [`Self::update`]. Each rebuilt window starts a new
    /// advisory time limit. Zero disables the limit.
    pub fn update_with_timeout(
        chunks: &[Self],
        a: &Text,
        b: &Text,
        edited: Side,
        changes: &ChangeDesc,
        config: DiffConfig,
        timeout: Duration,
    ) -> Vec<Self> {
        Self::update_with(chunks, (a, b), edited, None, changes, |a, b| {
            Ok::<_, Infallible>(config.presentable_chunk_diff(a, b, timeout))
        })
        .unwrap()
    }

    /// Update chunks with the same windows as [`Self::update`]. For each
    /// rebuilt window, the callback receives the current slice from A followed
    /// by the current slice from B. An empty edit does not call the override.
    /// Invalid callback ranges return an error instead of replacing the chunks.
    pub fn update_with_override(
        chunks: &[Self],
        a: &Text,
        b: &Text,
        edited: Side,
        changes: &ChangeDesc,
        diff_override: &DiffOverride,
    ) -> Result<Vec<Self>, InvalidDiffOverride> {
        Self::update_with(chunks, (a, b), edited, None, changes, |a, b| {
            diff_override.presentable_chunk_diff(a, b)
        })
    }

    fn build_for_session(
        a: &Text,
        b: &Text,
        config: DiffConfig,
        policy: &SessionDiff,
    ) -> Result<Arc<[Self]>, ConfigurationError> {
        let chunks = match &policy.diff_override {
            Some(diff_override) => Self::build_with_override(a, b, diff_override)
                .map_err(|_| ConfigurationError::InvalidFieldData)?,
            None => Self::build_with_timeout(a, b, config, policy.timeout),
        };
        Ok(chunks.into())
    }

    fn update_for_session(
        chunks: &[Self],
        docs: (&Text, &Text),
        edited: Side,
        previous: &Text,
        changes: &ChangeDesc,
        config: DiffConfig,
        policy: &SessionDiff,
    ) -> Result<Arc<[Self]>, ConfigurationError> {
        Self::update_with(
            chunks,
            docs,
            edited,
            Some(previous),
            changes,
            |a, b| match &policy.diff_override {
                Some(diff_override) => diff_override.presentable_chunk_diff(a, b),
                None => Ok(config.presentable_chunk_diff(a, b, policy.timeout)),
            },
        )
        .map(Into::into)
        .map_err(|_| ConfigurationError::InvalidFieldData)
    }

    fn update_with<E>(
        chunks: &[Self],
        docs: (&Text, &Text),
        edited: Side,
        previous: Option<&Text>,
        changes: &ChangeDesc,
        diff: impl Fn(&Text, &Text) -> Result<Diff, E>,
    ) -> Result<Vec<Self>, E> {
        update::update(chunks, docs, edited, previous, changes, &diff).unwrap_or_else(|| {
            let (a, b) = docs;
            Ok(build(a, b, diff(a, b)?))
        })
    }
}

fn build(a: &Text, b: &Text, diff: Diff) -> Vec<Chunk> {
    build_window(a, b, diff, [true, true])
}

fn build_window(a: &Text, b: &Text, diff: Diff, ends_at_eof: [bool; 2]) -> Vec<Chunk> {
    let Diff {
        mut changes,
        precise,
    } = diff;
    if changes.is_empty() {
        return Vec::new();
    }
    diff::join_chunk_gaps(&mut changes, a, b);
    let mut chunks = Vec::new();
    let mut changes = changes.into_iter().peekable();
    while let Some(mut change) = changes.next() {
        let next = changes
            .peek()
            .map_or((a.len(), b.len()), |next| (next.a.start, next.b.start));
        let unshifted = align_line_change(a, b, &mut change, next);
        let (from_a, from_b) = (
            a.line_at(change.a.start).unwrap().range.start,
            b.line_at(change.b.start).unwrap().range.start,
        );
        let (line_a, line_b) = (line_range(a, change.a.end), line_range(b, change.b.end));
        let (to_a, to_b, terminal_line) =
            if line_a.start == change.a.end && line_b.start == change.b.end {
                (change.a.end, change.b.end, None)
            } else {
                let terminal_line = if ends_at_eof[0] && line_a.is_empty() {
                    Some(Side::A)
                } else if ends_at_eof[1] && line_b.is_empty() {
                    Some(Side::B)
                } else {
                    None
                };
                (line_a.end, line_b.end, terminal_line)
            };
        if let Some(previous) = chunks.last_mut()
            && near(previous, from_a, from_b, (a, b))
        {
            // Use the shifted span for line bounds. Keep the original span
            // if it still fits inside the combined chunk.
            let change = unshifted
                .filter(|ch| ch.a.start >= previous.a.start && ch.b.start >= previous.b.start)
                .unwrap_or(change);
            previous.a.end = to_a;
            previous.b.end = to_b;
            previous.terminal_line = terminal_line;
            Arc::make_mut(&mut previous.changes).push(relative_change(
                change,
                previous.a.start,
                previous.b.start,
            ));
        } else {
            chunks.push(Chunk {
                a: from_a..to_a,
                b: from_b..to_b,
                changes: Arc::new(vec![relative_change(change, from_a, from_b)]),
                precise,
                terminal_line,
            });
        }
    }
    chunks
}

fn relative_change(change: DiffChange, from_a: usize, from_b: usize) -> DiffChange {
    DiffChange {
        a: change.a.start - from_a..change.a.end - from_a,
        b: change.b.start - from_b..change.b.end - from_b,
    }
}

fn align_line_change(
    a: &Text,
    b: &Text,
    change: &mut DiffChange,
    (next_a, next_b): (usize, usize),
) -> Option<DiffChange> {
    let width = ending_width(a, change.a.start);
    let shared_lf_tail = a.splits_raw_crlf(change.a.start) && b.splits_raw_crlf(change.b.start);
    let prefix = if shared_lf_tail {
        // The byte-based display diff may already leave the CR unchanged.
        1
    } else if width != 0 && ending_width(b, change.b.start) == width {
        width
    } else {
        return None;
    };
    let can_rotate_past = |text: &Text, end| {
        // The matching LF at the far end can also be part of CRLF.
        ending_width(text, end) == prefix || shared_lf_tail && text.splits_raw_crlf(end)
    };
    if change.a.is_empty()
        && change.b.is_empty()
        && change.a.start + prefix <= next_a
        && change.b.start + prefix <= next_b
    {
        // An empty span at a shared break belongs on the following line.
        // Keep its relative offsets nonnegative without painting the break.
        change.a = offset(&change.a, prefix);
        change.b = offset(&change.b, prefix);
    } else if change.a.len() >= prefix && change.b.len() >= prefix {
        // Group on the following line, but keep the shared break in the
        // original span if both sides fit inside an earlier chunk.
        let unshifted = (!shared_lf_tail).then(|| change.clone());
        change.a.start += prefix;
        change.b.start += prefix;
        return unshifted;
    } else if change.a.is_empty() != change.b.is_empty()
        && change.a.len().max(change.b.len()) >= prefix
        && change.a.end + prefix <= next_a
        && change.b.end + prefix <= next_b
        && can_rotate_past(a, change.a.end)
        && can_rotate_past(b, change.b.end)
    {
        let unshifted = (!shared_lf_tail).then(|| change.clone());
        // Rotate a pure insertion or deletion past the shared break.
        // Keep the extra ending for a changed blank line.
        change.a = offset(&change.a, prefix);
        change.b = offset(&change.b, prefix);
        return unshifted;
    }
    None
}

fn ending_width(text: &Text, at: usize) -> usize {
    if matches!(text.as_str().as_bytes().get(at), Some(b'\r' | b'\n'))
        && text.line_at(at).is_some_and(|line| line.range.end == at)
    {
        line_break_width(text, at)
    } else {
        0
    }
}

// Unlike Text::line_at, include the ending of the line, if there is one.
fn line_range(text: &Text, at: usize) -> Range<usize> {
    let line = text.line_at(at).unwrap().range;
    line.start..line.end + line_break_width(text, line.end)
}

fn line_break_width(text: &Text, line_end: usize) -> usize {
    if line_end == text.len() {
        0
    } else {
        1 + usize::from(text.splits_raw_crlf(line_end + 1))
    }
}

fn offset(range: &Range<usize>, by: usize) -> Range<usize> {
    range.start + by..range.end + by
}

fn near(previous: &Chunk, start_a: usize, start_b: usize, docs: (&Text, &Text)) -> bool {
    // A blank line is one separator in upstream Text, even when it takes
    // two bytes in the native document.
    let within_one_break = |end, start: usize, text: &Text| {
        let gap = start.saturating_sub(end);
        gap <= 1 || gap == 2 && text.splits_raw_crlf(end + 1)
    };
    within_one_break(previous.a.end, start_a, docs.0)
        || within_one_break(previous.b.end, start_b, docs.1)
}
