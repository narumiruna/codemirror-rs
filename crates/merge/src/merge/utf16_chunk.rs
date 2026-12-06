use std::{ops::Range, sync::Arc};

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, ChangeSpec, EditorState, Text, TextInput},
};

use super::{DiffConfig, Side, Utf16Diff, Utf16DiffChange};

mod update;

/// Changed unit ranges relative to the two chunk starts. A shared break
/// immediately before the chunk can have the relative position `-1`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ChunkChange {
    pub a: Range<isize>,
    pub b: Range<isize>,
}

/// A group of changed lines in UTF-16 coordinates.
///
/// The diff sees LF for each stored break and all other units as content.
/// Grouping uses the stored line boundaries, not every LF in the diff input.
/// Given the same display diff, the geometry matches CodeMirror 6.13.0.
/// The native diff can choose different ranges from the upstream diff.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16Chunk {
    a: Range<usize>,
    b: Range<usize>,
    changes: Arc<Vec<Utf16ChunkChange>>,
    precise: bool,
}

impl Utf16Chunk {
    /// Build fresh chunks with the default UTF-16 diff settings.
    pub fn build(a: &Text, b: &Text) -> Vec<Self> {
        Self::build_with_config(a, b, DiffConfig::default())
    }

    /// Build fresh chunks using the configured UTF-16 display diff.
    pub fn build_with_config(a: &Text, b: &Text, config: DiffConfig) -> Vec<Self> {
        let diff = config.presentable_diff_utf16(&a.to_units(), &b.to_units());
        assemble(a, b, diff)
    }

    /// Group a supplied diff without applying display normalization or
    /// changing its absolute offsets. Return [`EditError::InvalidRange`] for invalid or
    /// unordered ranges, or for gaps with unequal flattened code units.
    /// Endpoints can split surrogate pairs. Zero-width changes are allowed.
    pub fn build_from_diff(a: &Text, b: &Text, diff: Utf16Diff) -> Result<Vec<Self>, EditError> {
        if !valid_diff(a, b, diff.changes.iter().cloned()) {
            return Err(EditError::InvalidRange);
        }
        Ok(assemble(a, b, diff))
    }

    /// Update chunks after a UTF-16 edit to either side. Supply both current
    /// documents, the edited side before the edit, and the exact change set.
    /// The input chunks must describe `before` and the unchanged peer.
    ///
    /// Uses the 1,000-unit windows from CodeMirror 6.13.0. Chunks outside
    /// those windows share their old relative change lists and keep their
    /// precision. They do not merge with rebuilt chunks. Each window uses the
    /// configured native display diff, which can differ from the upstream one.
    /// If the splice overlaps chunk ranges or fails validation, this builds
    /// fresh chunks. Validation checks unchanged gaps as well as the windows.
    ///
    /// Returns [`EditError::MismatchedLength`] for an inconsistent edit length,
    /// [`EditError::MismatchedSnapshot`] if applying the edit does not produce
    /// the current text with the same stored breaks, or [`EditError::InvalidRange`]
    /// if the old chunk geometry or unchanged unit gaps are inconsistent.
    /// These checks cannot determine how the old diff was chosen within its
    /// changed ranges.
    pub fn update(
        chunks: &[Self],
        a: &Text,
        b: &Text,
        edited: Side,
        before: &Text,
        changes: &ChangeSet,
        config: DiffConfig,
    ) -> Result<Vec<Self>, EditError> {
        Self::update_docs(chunks, [a, b], edited, before, changes, config, false)
    }

    // Only unified snapshots with distinct first and last original effects
    // can update chunks whose unchanged gaps no longer match the documents.
    pub(super) fn update_docs(
        chunks: &[Self],
        docs: [&Text; 2],
        edited: Side,
        before: &Text,
        changes: &ChangeSet,
        config: DiffConfig,
        allow_mixed_original: bool,
    ) -> Result<Vec<Self>, EditError> {
        let side = usize::from(edited == Side::B);
        let mut old = docs;
        old[side] = before;
        if changes.length() != before.len() || changes.new_length() != docs[side].len() {
            return Err(EditError::MismatchedLength);
        }
        if changes.apply(before)? != *docs[side] {
            return Err(EditError::MismatchedSnapshot);
        }
        let valid_old = update::valid_chunks(chunks, old);
        if !valid_old && !allow_mixed_original {
            return Err(EditError::InvalidRange);
        }
        if changes.is_empty() {
            return Ok(chunks.to_vec());
        }
        Ok(update::incremental(
            chunks,
            docs,
            old.map(Text::len),
            side,
            changes.desc(),
            config,
        )
        .filter(|result| !valid_old || update::valid_chunks(result, docs))
        .unwrap_or_else(|| Self::build_with_config(docs[0], docs[1], config)))
    }

    /// The line range on this side. It is empty if this side covers no lines.
    /// Otherwise it ends one unit past the last changed line's content, even
    /// at EOF, where it can be one unit past the document length.
    pub fn range(&self, side: Side) -> Range<usize> {
        match side {
            Side::A => self.a.clone(),
            Side::B => self.b.clone(),
        }
    }

    /// End of the last changed line's content, or the start for an empty side.
    /// This position is always inside the document or at EOF.
    pub fn end(&self, side: Side) -> usize {
        let range = self.range(side);
        range.start.max(range.end.saturating_sub(1))
    }

    /// The changes in chunk-relative UTF-16 coordinates.
    pub fn changes(&self) -> &[Utf16ChunkChange] {
        &self.changes
    }

    /// Whether an incremental update retained this relative change list.
    /// The chunk can move or change index. Use the current chunk for document
    /// positions and reverts. Cloning a chunk preserves its list identity.
    pub fn shares_changes_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.changes, &other.changes)
    }

    pub(super) fn change_list(&self) -> &Arc<Vec<Utf16ChunkChange>> {
        &self.changes
    }

    /// The same changes in document coordinates, including any shared break.
    pub fn absolute_changes(&self) -> impl Iterator<Item = Utf16DiffChange> + '_ {
        self.changes.iter().map(|ch| Utf16DiffChange {
            a: absolute(&ch.a, self.a.start),
            b: absolute(&ch.b, self.b.start),
        })
    }

    /// False if the diff was marked coarse.
    pub fn precise(&self) -> bool {
        self.precise
    }

    /// Plan a side-by-side revert without applying it or running filters.
    /// Use the states whose documents built this chunk. Write source breaks
    /// with the source separator, then parse the insertion with the target
    /// separator, like a stock revert. Clamp the target's virtual end to EOF.
    pub fn revert_changes(
        &self,
        a: &EditorState,
        b: &EditorState,
        destination: Side,
    ) -> Result<ChangeSet, EditError> {
        let (source, target) = match destination {
            Side::A => (b, a),
            Side::B => (a, b),
        };
        let source_range = self.range(destination.other());
        let target_range = self.range(destination);
        let target_len = target.text().len();
        let mut insert = source.slice_doc(source_range.start..self.end(destination.other()))?;
        if !source_range.is_empty() && target_range.end <= target_len {
            insert.extend_from_slice(source.line_break());
        }
        target.changes(&[ChangeSpec {
            range: target_range.start..target_range.end.min(target_len),
            insert: TextInput::Units(&insert),
        }])
    }
}

fn valid_diff(a: &Text, b: &Text, changes: impl IntoIterator<Item = Utf16DiffChange>) -> bool {
    let equal = |a_range, b_range| {
        a.iter_units(a_range)
            .is_ok_and(|a| b.iter_units(b_range).is_ok_and(|b| a.eq(b)))
    };
    let (mut a_end, mut b_end) = (0, 0);
    for ch in changes {
        if ch.a.start > ch.a.end
            || ch.b.start > ch.b.end
            || ch.a.end > a.len()
            || ch.b.end > b.len()
            || !equal(a_end..ch.a.start, b_end..ch.b.start)
        {
            return false;
        }
        (a_end, b_end) = (ch.a.end, ch.b.end);
    }
    equal(a_end..a.len(), b_end..b.len())
}

fn chunk_start(a: &Text, b: &Text, ch: &Utf16DiffChange) -> (usize, usize) {
    let start_a = a.line_at(ch.a.start).unwrap().range;
    let start_b = b.line_at(ch.b.start).unwrap().range;
    if ch.a.start == start_a.end
        && ch.b.start == start_b.end
        && ch.a.start < a.len()
        && ch.b.start < b.len()
    {
        // Both starts are on stored breaks. Group on the next lines
        // without shifting the actual change.
        (ch.a.start + 1, ch.b.start + 1)
    } else {
        (start_a.start, start_b.start)
    }
}

fn chunk_end(a: &Text, b: &Text, ch: &Utf16DiffChange) -> (usize, usize) {
    let end_a = a.line_at(ch.a.end).unwrap().range;
    let end_b = b.line_at(ch.b.end).unwrap().range;
    if ch.a.end == end_a.start && ch.b.end == end_b.start {
        (ch.a.end, ch.b.end)
    } else {
        (end_a.end + 1, end_b.end + 1)
    }
}

fn assemble(a: &Text, b: &Text, diff: Utf16Diff) -> Vec<Utf16Chunk> {
    let mut chunks: Vec<Utf16Chunk> = Vec::new();
    for ch in diff.changes {
        let (from_a, from_b) = chunk_start(a, b, &ch);
        let (to_a, to_b) = chunk_end(a, b, &ch);
        if let Some(previous) = chunks.last_mut()
            && (from_a <= previous.a.end + 1 || from_b <= previous.b.end + 1)
        {
            previous.a.end = to_a;
            previous.b.end = to_b;
            Arc::make_mut(&mut previous.changes).push(relative(
                ch,
                previous.a.start,
                previous.b.start,
            ));
        } else {
            chunks.push(Utf16Chunk {
                a: from_a..to_a,
                b: from_b..to_b,
                changes: Arc::new(vec![relative(ch, from_a, from_b)]),
                precise: diff.precise,
            });
        }
    }
    // A zero-width change at a shared break can have an end before the
    // chosen start. Clamp only after grouping, leaving the change intact.
    for chunk in &mut chunks {
        chunk.a.end = chunk.a.end.max(chunk.a.start);
        chunk.b.end = chunk.b.end.max(chunk.b.start);
    }
    chunks
}

fn relative(ch: Utf16DiffChange, from_a: usize, from_b: usize) -> Utf16ChunkChange {
    // Text lengths fit in isize, including the extra virtual unit.
    let relative = |range: Range<usize>, from: usize| {
        range.start as isize - from as isize..range.end as isize - from as isize
    };
    Utf16ChunkChange {
        a: relative(ch.a, from_a),
        b: relative(ch.b, from_b),
    }
}

fn absolute(range: &Range<isize>, from: usize) -> Range<usize> {
    from.checked_add_signed(range.start).unwrap()..from.checked_add_signed(range.end).unwrap()
}
