//! Native diff, merge chunks, and headless merge views.
//!
//! Adapted from `@codemirror/merge` 6.13.0. See
//! `docs/licenses/codemirror-merge.txt` for the upstream MIT notice.
//!
//! Offsets are UTF-8 bytes. Chunks preserve LF and CRLF and end at real EOF.
//! The diff uses a bounded work budget and UTF-16 alignment in its main search.
//! Merge sessions join adjacent edit sections before adding 1,000 UTF-16 units
//! of context on each side. CRLF counts as one line break. A session rebuilds
//! from the full documents if a window would split a scalar or CRLF, or cannot
//! be grouped on paired lines.
//! During a windowed session update, newly built chunks stay separate from
//! retained chunks, even if they are adjacent. Standalone chunk updates use
//! byte margins and line boundaries and can join such chunks. When a pure
//! insertion or deletion can move past a shared line ending, chunk grouping
//! uses the shifted change. Grouping also puts a two-sided change after its
//! shared leading LF or CRLF. If either change joins an earlier chunk, its
//! reported span keeps the original start when it is inside that chunk and
//! does not split CRLF. A changed blank line keeps its LF or
//! CRLF in the chunk even when upstream reports an empty range. Chunk display
//! joins gaps of up to two logical UTF-16 units. The built-in chunk diff
//! searches windows with only CRLF line endings as logical LF text, then maps
//! the results back to the original bytes. Mixed endings and checked override
//! input keep their original bytes. Raw-string display diff counts both
//! characters of CRLF. Chunk grouping and precision can differ from upstream.
//!
//! Unified merge exposes control metadata, commands, and plaintext deleted
//! block plans, not a rendered view. Large deleted blocks have an expansion
//! control; hosts track its activation and request the expanded plan.
//! Navigation sends a reversed scroll range covering the destination chunk.
//! In side-by-side merge, hosts can plan visible revert controls from viewport
//! endpoints and aligned block tops. Use [`MergeSpacer::map`] to carry installed
//! alignment spacers through edits before measuring again. There are no custom
//! widget or button callbacks.

use std::{convert::Infallible, ops::Range, sync::Arc, time::Duration};

use crate::{ChangeDesc, ConfigurationError, EditError, Text};

mod alignment;
mod diff;
mod paint;
mod projection;
mod session;
mod side_by_side;
mod update;

pub use alignment::{MergePaneGeometry, MergeSpacer};
pub use diff::{
    Diff, DiffChange, DiffConfig, DiffOverride, InvalidDiffOverride, diff, presentable_diff,
};
pub use paint::{MergeChangePaint, merge_change_paint};
pub use projection::{CollapseConfig, MergeProjection, ProjectionRow};
pub use session::{
    InlineMergeChunk, InlineMergeDeletion, MergeChunks, MergeControl, MergeControlKind,
    MergeDeletedBlock, MergeDeletedGap, MergeDeletedLine, UnifiedMerge, UnifiedMergeConfig,
    accept_chunk, get_chunks, get_original_doc, go_to_next_chunk, go_to_previous_chunk,
    inline_merge_chunk, original_doc_change_effect, reject_chunk, unified_merge_deleted_block,
    unified_merge_expanded_deleted_block, unified_merge_state, unified_merge_view,
    unified_merge_view_with_override, unified_merge_view_with_timeout,
};
pub use side_by_side::{MeasuredRevertControl, MergeView, MergeViewConfig, RevertControl};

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
    changes: Vec<DiffChange>,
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
    /// count CRLF as one logical UTF-16 unit when measuring a short insertion
    /// or deletion. Built-in search also projects uniform CRLF windows of
    /// at most 512 bytes per side. Chunk offsets and input retain both bytes.
    pub fn build(a: &Text, b: &Text) -> Vec<Self> {
        Self::build_with_config(a, b, DiffConfig::default())
    }

    pub fn build_with_config(a: &Text, b: &Text, config: DiffConfig) -> Vec<Self> {
        Self::build_with_timeout(a, b, config, Duration::ZERO)
    }

    /// Build chunks as in [`Self::build`] with the advisory time limit of
    /// [`DiffConfig::diff_with_timeout`]. The scan-limit size cutoffs count a
    /// CRLF in the search window as one UTF-16 unit, without changing the bytes.
    pub fn build_with_timeout(
        a: &Text,
        b: &Text,
        config: DiffConfig,
        timeout: Duration,
    ) -> Vec<Self> {
        let (a, b) = (a.as_str(), b.as_str());
        build(a, b, config.presentable_chunk_diff(a, b, timeout))
    }

    /// Build chunks from the checked override and the native display and line
    /// rules. Return an error if the override returns invalid ranges.
    pub fn build_with_override(
        a: &Text,
        b: &Text,
        diff_override: &DiffOverride,
    ) -> Result<Vec<Self>, InvalidDiffOverride> {
        let (a, b) = (a.as_str(), b.as_str());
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
        diff: impl Fn(&str, &str) -> Result<Diff, E>,
    ) -> Result<Vec<Self>, E> {
        update::update(chunks, docs, edited, previous, changes, &diff).unwrap_or_else(|| {
            let (a, b) = (docs.0.as_str(), docs.1.as_str());
            Ok(build(a, b, diff(a, b)?))
        })
    }
}

fn build(a: &str, b: &str, diff: Diff) -> Vec<Chunk> {
    build_window(a, b, diff, [true, true])
}

fn build_window(a: &str, b: &str, diff: Diff, ends_at_eof: [bool; 2]) -> Vec<Chunk> {
    let Diff {
        mut changes,
        precise,
    } = diff;
    if changes.is_empty() {
        return Vec::new();
    }
    diff::join_chunk_gaps(&mut changes, a, b);
    let (mut lines_a, mut lines_b) = (Lines::new(a), Lines::new(b));
    let mut chunks = Vec::new();
    let mut changes = changes.into_iter().peekable();
    while let Some(mut change) = changes.next() {
        let next = changes
            .peek()
            .map_or((a.len(), b.len()), |next| (next.a.start, next.b.start));
        let unshifted = align_line_change(a, b, &mut change, next);
        let (from_a, from_b) = (
            lines_a.at(change.a.start).start,
            lines_b.at(change.b.start).start,
        );
        let (line_a, line_b) = (lines_a.at(change.a.end), lines_b.at(change.b.end));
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
            previous
                .changes
                .push(relative_change(change, previous.a.start, previous.b.start));
        } else {
            chunks.push(Chunk {
                a: from_a..to_a,
                b: from_b..to_b,
                changes: vec![relative_change(change, from_a, from_b)],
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
    a: &str,
    b: &str,
    change: &mut DiffChange,
    (next_a, next_b): (usize, usize),
) -> Option<DiffChange> {
    let inside_crlf =
        |text: &str, pos: usize| pos > 0 && text.as_bytes().get(pos - 1..=pos) == Some(b"\r\n");
    let width = ending_width(a, change.a.start);
    let shared_lf_tail = inside_crlf(a, change.a.start) && inside_crlf(b, change.b.start);
    let prefix = if shared_lf_tail {
        // The byte-based display diff may already leave the CR unchanged.
        1
    } else if width != 0 && ending_width(b, change.b.start) == width {
        width
    } else {
        return None;
    };
    let can_rotate_past = |text: &str, end| {
        if shared_lf_tail {
            // The matching LF at the far end can also be part of CRLF.
            text.as_bytes().get(end) == Some(&b'\n')
        } else {
            ending_width(text, end) == prefix
        }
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

fn ending_width(text: &str, at: usize) -> usize {
    match text.as_bytes().get(at..) {
        Some([b'\r', b'\n', ..]) => 2,
        Some([b'\n', ..]) if at == 0 || text.as_bytes()[at - 1] != b'\r' => 1,
        _ => 0,
    }
}

fn offset(range: &Range<usize>, by: usize) -> Range<usize> {
    range.start + by..range.end + by
}

fn near(previous: &Chunk, start_a: usize, start_b: usize, docs: (&str, &str)) -> bool {
    // A blank line is one separator in upstream Text, even when it takes
    // two bytes in the native document.
    let within_one_break = |end, start: usize, text: &str| {
        let gap = start.saturating_sub(end);
        gap <= 1 || gap == 2 && text.as_bytes().get(end..start) == Some(b"\r\n")
    };
    within_one_break(previous.a.end, start_a, docs.0)
        || within_one_break(previous.b.end, start_b, docs.1)
}

// Diff positions on each side are ordered. Scan each line ending at most once.
struct Lines<'a> {
    remaining: std::str::MatchIndices<'a, char>,
    len: usize,
    line: Range<usize>,
    has_ending: bool,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut remaining = text.match_indices('\n');
        let ending = remaining.next();
        Self {
            remaining,
            len: text.len(),
            line: 0..ending.map_or(text.len(), |(pos, _)| pos + 1),
            has_ending: ending.is_some(),
        }
    }

    fn at(&mut self, pos: usize) -> Range<usize> {
        while self.has_ending && pos >= self.line.end {
            let ending = self.remaining.next();
            self.line = self.line.end..ending.map_or(self.len, |(pos, _)| pos + 1);
            self.has_ending = ending.is_some();
        }
        self.line.clone()
    }
}
