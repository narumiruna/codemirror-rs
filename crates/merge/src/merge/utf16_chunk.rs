use std::{ops::Range, sync::Arc};

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, ChangeSpec, EditorState, Text, TextInput},
};

use super::{DiffConfig, Side, Utf16Diff, Utf16DiffChange, Utf16DiffPolicy};

mod update;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GapCheck {
    Exact,
    Declared,
    // A direct original effect supplies its result text independently of its
    // changeset. Use the description for windows, not the inserted payload.
    SuppliedOriginal,
    MixedOriginal,
}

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
    // Structural conversion only. The record may refer to a previous original.
    // Before exposing these descriptors for a document, check geometry_fits.
    pub(super) fn descriptor(raw: &super::stock::Chunk, prior: Option<&Self>) -> Option<Self> {
        let bounds = |from, to| -> Option<Range<usize>> {
            Some(usize::try_from(from).ok()?..usize::try_from(to).ok()?)
        };
        let a = bounds(raw.from_a, raw.to_a)?;
        let b = bounds(raw.from_b, raw.to_b)?;
        if a.start > a.end || b.start > b.end {
            return None;
        }
        let changes = if let Some(prior) = prior {
            prior.changes.clone()
        } else {
            Arc::new(
                raw.changes
                    .iter()
                    .map(|c| {
                        Some(Utf16ChunkChange {
                            a: isize::try_from(c.from_a).ok()?..isize::try_from(c.to_a).ok()?,
                            b: isize::try_from(c.from_b).ok()?..isize::try_from(c.to_b).ok()?,
                        })
                    })
                    .collect::<Option<_>>()?,
            )
        };
        for c in changes.iter() {
            for (start, range) in [(a.start, &c.a), (b.start, &c.b)] {
                if range.start > range.end {
                    return None;
                }
                start.checked_add_signed(range.start)?;
                start.checked_add_signed(range.end)?;
            }
        }
        Some(Self {
            a,
            b,
            changes,
            precise: raw.precise,
        })
    }

    pub(super) fn geometry_fits(chunks: &[Self], docs: [&Text; 2]) -> bool {
        update::valid_chunks(chunks, docs, false)
    }

    /// Build fresh chunks with the default UTF-16 diff settings.
    pub fn build(a: &Text, b: &Text) -> Vec<Self> {
        Self::build_with_config(a, b, DiffConfig::STANDALONE)
    }

    /// Build fresh chunks using the configured UTF-16 display diff.
    pub fn build_with_config(a: &Text, b: &Text, config: DiffConfig) -> Vec<Self> {
        let diff = config.presentable_diff_utf16(&a.to_units(), &b.to_units());
        assemble(a, b, diff)
    }

    pub fn build_with_policy(
        a: &Text,
        b: &Text,
        policy: &Utf16DiffPolicy,
    ) -> Result<Vec<Self>, EditError> {
        Ok(assemble(
            a,
            b,
            policy.presentable_diff(&a.to_units(), &b.to_units())?,
        ))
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
        Self::update_docs(
            chunks,
            [a, b],
            edited,
            before,
            changes,
            &config.into(),
            GapCheck::Exact,
        )
    }

    /// Incremental lossless diff accepting chunks with unreported gaps. A failed
    /// override is an error, not a reason to retry the callback on the full text.
    pub fn update_with_policy(
        chunks: &[Self],
        docs: [&Text; 2],
        edited: Side,
        before: &Text,
        changes: &ChangeSet,
        policy: &Utf16DiffPolicy,
    ) -> Result<Vec<Self>, EditError> {
        Self::update_docs(
            chunks,
            docs,
            edited,
            before,
            changes,
            policy,
            GapCheck::Declared,
        )
    }

    pub(super) fn update_docs(
        chunks: &[Self],
        docs: [&Text; 2],
        edited: Side,
        before: &Text,
        changes: &ChangeSet,
        policy: &Utf16DiffPolicy,
        check: GapCheck,
    ) -> Result<Vec<Self>, EditError> {
        let side = usize::from(edited == Side::B);
        let mut old = docs;
        old[side] = before;
        if changes.length() != before.len() || changes.new_length() != docs[side].len() {
            return Err(EditError::MismatchedLength);
        }
        if check != GapCheck::SuppliedOriginal && changes.apply(before)? != *docs[side] {
            return Err(EditError::MismatchedSnapshot);
        }
        let declared = matches!(check, GapCheck::Declared | GapCheck::SuppliedOriginal);
        let valid_old = update::valid_chunks(chunks, old, !declared);
        if !valid_old && check != GapCheck::MixedOriginal {
            return Err(EditError::InvalidRange);
        }
        if changes.is_empty() {
            return Ok(chunks.to_vec());
        }
        if let Some(result) = update::incremental(
            chunks,
            docs,
            old.map(Text::len),
            side,
            changes.desc(),
            policy,
            declared,
        )
        .transpose()?
        .filter(|result| !valid_old || update::valid_chunks(result, docs, !declared))
        {
            Ok(result)
        } else {
            Self::build_with_policy(docs[0], docs[1], policy)
        }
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

pub(super) fn assemble(a: &Text, b: &Text, diff: Utf16Diff) -> Vec<Utf16Chunk> {
    group_lines(a, b, &diff.changes, |a, b, changes| Utf16Chunk {
        changes: Arc::new(
            changes
                .iter()
                .cloned()
                .map(|c| relative(c, a.start, b.start))
                .collect(),
        ),
        a,
        b,
        precise: diff.precise,
    })
}

// Line lookup requires in-bounds endpoints on both sides. Grouping does not
// require that an individual change is a checked, ordered replacement.
pub(super) fn group_lines<T>(
    a: &Text,
    b: &Text,
    mut changes: &[Utf16DiffChange],
    mut emit: impl FnMut(Range<usize>, Range<usize>, &[Utf16DiffChange]) -> T,
) -> Vec<T> {
    let mut result = Vec::new();
    while let Some(first) = changes.first() {
        let (from_a, from_b) = chunk_start(a, b, first);
        let (mut to_a, mut to_b) = chunk_end(a, b, first);
        let mut n = 1;
        while let Some(next) = changes.get(n) {
            let (x, y) = chunk_start(a, b, next);
            if x > to_a + 1 && y > to_b + 1 {
                break;
            }
            (to_a, to_b) = chunk_end(a, b, next);
            n += 1;
        }
        // A zero-width change on a shared break may end before the start.
        // Clamp only the group bounds; keep every relative change as returned.
        result.push(emit(
            from_a..to_a.max(from_a),
            from_b..to_b.max(from_b),
            &changes[..n],
        ));
        changes = &changes[n..];
    }
    result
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
