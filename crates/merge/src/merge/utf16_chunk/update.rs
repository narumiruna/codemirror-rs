use std::ops::Range;

use codemirror_state::utf16::{ChangeDesc, Text};

use super::{EditError, Utf16Chunk, Utf16DiffPolicy, assemble, chunk_end, chunk_start, valid_diff};

const MARGIN: usize = 1_000;

pub(super) fn valid_chunks(chunks: &[Utf16Chunk], [a, b]: [&Text; 2], check_gaps: bool) -> bool {
    let mut changes = chunks.iter().flat_map(Utf16Chunk::absolute_changes);
    let valid = if check_gaps {
        valid_diff(a, b, changes)
    } else {
        let mut ends = [0, 0];
        changes.all(|c| {
            let valid = ends[0] <= c.a.start
                && c.a.start <= c.a.end
                && c.a.end <= a.len()
                && ends[1] <= c.b.start
                && c.b.start <= c.b.end
                && c.b.end <= b.len();
            ends = [c.a.end, c.b.end];
            valid
        })
    };
    if !valid {
        return false;
    }
    let mut ends = (0, 0);
    for chunk in chunks {
        let mut changes = chunk.absolute_changes();
        let Some(first) = changes.next() else {
            return false;
        };
        let (from_a, from_b) = chunk_start(a, b, &first);
        let (to_a, to_b) = chunk_end(a, b, &changes.last().unwrap_or(first));
        if ends.0 > from_a
            || ends.1 > from_b
            || chunk.a != (from_a..to_a.max(from_a))
            || chunk.b != (from_b..to_b.max(from_b))
        {
            return false;
        }
        ends = (chunk.a.end, chunk.b.end);
    }
    true
}

pub(super) fn incremental(
    chunks: &[Utf16Chunk],
    docs: [&Text; 2],
    old_len: [usize; 2],
    side: usize,
    changes: &ChangeDesc,
    policy: &Utf16DiffPolicy,
    clip_gaps: bool,
) -> Option<Result<Vec<Utf16Chunk>, EditError>> {
    let windows = plan(chunks, old_len, side, changes)?;
    let (mut remaining, mut offset) = (chunks.iter().peekable(), 0);
    let mut result = Vec::new();
    for window in windows {
        // Keep old chunks ending at or before both window starts. Compare in
        // old coordinates so a length change does not misclassify a chunk.
        while let Some(chunk) =
            remaining.next_if(|ch| ch.a.end <= window.from[0] && ch.b.end <= window.from[1])
        {
            result.push(shift(chunk, side, offset)?);
        }
        let (mut from, mut to) = (window.from, window.to);
        from[side] = from[side].checked_add_signed(offset)?;
        offset += window.delta;
        to[side] = to[side].checked_add_signed(offset)?;
        let a = window_units(docs[0], from[0]..to[0], clip_gaps)?;
        let b = window_units(docs[1], from[1]..to[1], clip_gaps)?;
        let mut diff = match policy.presentable_diff(&a, &b) {
            Ok(diff) => diff,
            Err(error) => return Some(Err(error)),
        };
        if !diff.changes.is_empty() && (from[0] > docs[0].len() || from[1] > docs[1].len()) {
            // sliceString clips the input, but toChunks still uses the original
            // offsets. JS lineAt would throw for this nonempty callback result.
            return Some(Err(EditError::InvalidRange));
        }
        for ch in &mut diff.changes {
            ch.a = ch.a.start + from[0]..ch.a.end + from[0];
            ch.b = ch.b.start + from[1]..ch.b.end + from[1];
        }
        // Use real line boundaries, not synthetic boundaries at the cuts.
        result.extend(assemble(docs[0], docs[1], diff));
        // A chunk starting exactly at either end belongs to this window.
        while remaining
            .next_if(|ch| ch.a.start <= window.to[0] || ch.b.start <= window.to[1])
            .is_some()
        {}
    }
    for chunk in remaining {
        result.push(shift(chunk, side, offset)?);
    }
    Some(Ok(result))
}

fn shift(chunk: &Utf16Chunk, side: usize, offset: isize) -> Option<Utf16Chunk> {
    let mut chunk = chunk.clone();
    let edited = if side == 0 {
        &mut chunk.a
    } else {
        &mut chunk.b
    };
    *edited = edited.start.checked_add_signed(offset)?..edited.end.checked_add_signed(offset)?;
    // A shared break can be at relative -1. It must not move before BOF.
    let first = chunk.changes.first()?;
    edited
        .start
        .checked_add_signed([first.a.start, first.b.start][side])?;
    Some(chunk)
}

fn window_units(doc: &Text, range: Range<usize>, clip_gaps: bool) -> Option<Vec<u16>> {
    // An override can leave the two sides with unequal unreported gaps.
    let from = if clip_gaps {
        range.start.min(doc.len())
    } else {
        (range.end <= doc.len() + 1).then_some(range.start)?
    };
    Some(
        doc.iter_units(from..range.end.min(doc.len()).max(from))
            .ok()?
            .collect(),
    )
}

struct Window {
    from: [usize; 2],
    to: [usize; 2],
    delta: isize,
}

fn plan(
    chunks: &[Utf16Chunk],
    old_len: [usize; 2],
    side: usize,
    changes: &ChangeDesc,
) -> Option<Vec<Window>> {
    let mut windows: Vec<Window> = Vec::new();
    for (old, new) in changes.changed_range_groups() {
        let from = if old.start <= MARGIN {
            [0, 0]
        } else {
            anchor(chunks, side, old.start - MARGIN, true)?
        };
        let to = if old.end + MARGIN >= old_len[side] {
            old_len
        } else {
            anchor(chunks, side, old.end + MARGIN, false)?
        };
        let delta = new.len() as isize - old.len() as isize;
        if let Some(last) = windows.last_mut()
            && last.to[0] >= from[0]
        {
            last.to = to;
            last.delta += delta;
        } else {
            // Do not treat an overlap on B alone as two independent diffs.
            if windows.last().is_some_and(|w| w.to[1] > from[1]) {
                return None;
            }
            windows.push(Window { from, to, delta });
        }
    }
    Some(windows)
}

fn anchor(chunks: &[Utf16Chunk], side: usize, pos: usize, start: bool) -> Option<[usize; 2]> {
    let index = chunks.partition_point(|chunk| [&chunk.a, &chunk.b][side].end <= pos);
    if let Some(chunk) = chunks.get(index)
        && [&chunk.a, &chunk.b][side].start <= pos
    {
        return Some(if start {
            [chunk.a.start, chunk.b.start]
        } else {
            [chunk.a.end, chunk.b.end]
        });
    }
    let ends = chunks[..index]
        .last()
        .map_or([0, 0], |c| [c.a.end, c.b.end]);
    let distance = pos.checked_sub(ends[side])?;
    Some([
        ends[0].checked_add(distance)?,
        ends[1].checked_add(distance)?,
    ])
}
