use std::{ops::Range, sync::Arc};

use super::{Chunk, Diff, DiffChange, Side, build_window, line_range, near, offset};
use crate::{ChangeDesc, Text};

const MARGIN: usize = 1_000;

// None requests a full rebuild. A build error must reach the caller instead.
pub(super) fn update<E>(
    chunks: &[Chunk],
    docs: (&Text, &Text),
    side: Side,
    previous: Option<&Text>,
    changes: &ChangeDesc,
    diff: impl Fn(&Text, &Text) -> Result<Diff, E>,
) -> Option<Result<Vec<Chunk>, E>> {
    let (edited, other) = sides(side, docs.0, docs.1);
    if changes.new_length() != edited.len()
        || previous.is_some_and(|text| text.len() != changes.length())
    {
        return None;
    }
    if changes.is_empty() {
        return Some(Ok(chunks.to_vec()));
    }
    let windows = plan(chunks, side, previous, edited, other, changes)?;
    // Check that the exact callback windows can be grouped on real lines before
    // calling an override. Use only unchanged padding, outside retained chunks.
    let groups = if let Some(previous) = previous {
        Some(grouping_windows(
            &windows,
            chunks,
            side,
            (edited, other),
            previous,
            changes,
        )?)
    } else {
        None
    };
    // The pinned session groups changes inside each diff window, not across
    // boundaries with retained chunks. Keep coalescing for standalone updates.
    let coalesce = previous.is_none().then_some(docs);
    let mut result = Vec::new();
    let (mut index, mut old_base, mut new_base) = (0, 0, 0);
    for (i, window) in windows.into_iter().enumerate() {
        reuse(
            &mut result,
            chunks.get(index..window.chunks.start)?,
            side,
            old_base,
            new_base,
            coalesce,
        )?;
        let (a, b) = sides(side, &window.edited, &window.other);
        let (ga, gb) = groups
            .as_ref()
            .map_or((a, b), |groups| sides(side, &groups[i].0, &groups[i].1));
        // Keep the recorded line breaks in the exact diff windows.
        let (window_a, window_b) = (
            docs.0.slice_owned(a.clone())?,
            docs.1.slice_owned(b.clone())?,
        );
        let mut diff = match diff(&window_a, &window_b) {
            Ok(diff) => diff,
            Err(error) => return Some(Err(error)),
        };
        for change in &mut diff.changes {
            change.a = offset(&change.a, a.start - ga.start);
            change.b = offset(&change.b, b.start - gb.start);
        }
        let ends_at_eof = [ga.end == docs.0.len(), gb.end == docs.1.len()];
        let group_a = if ga == a {
            window_a
        } else {
            docs.0.slice_owned(ga.clone())?
        };
        let group_b = if gb == b {
            window_b
        } else {
            docs.1.slice_owned(gb.clone())?
        };
        for mut chunk in build_window(&group_a, &group_b, diff, ends_at_eof) {
            chunk.a = offset(&chunk.a, ga.start);
            chunk.b = offset(&chunk.b, gb.start);
            push(&mut result, chunk, coalesce)?;
        }
        (index, old_base, new_base) = (window.chunks.end, window.old.end, window.edited.end);
    }
    reuse(
        &mut result,
        chunks.get(index..)?,
        side,
        old_base,
        new_base,
        coalesce,
    )?;
    Some(Ok(result))
}

struct Window {
    chunks: Range<usize>,
    old: Range<usize>,
    edited: Range<usize>,
    other: Range<usize>,
}

fn plan(
    chunks: &[Chunk],
    side: Side,
    previous: Option<&Text>,
    edited: &Text,
    other: &Text,
    changes: &ChangeDesc,
) -> Option<Vec<Window>> {
    let old_len = changes.length();
    let round_lines = previous.is_none();
    let mut windows: Vec<Window> = Vec::new();
    let mut changed = changes.changed_ranges().peekable();
    while let Some((mut old, mut new)) = changed.next() {
        if previous.is_some() {
            // The pinned session joins adjacent edit sections before adding
            // context. Only the outer endpoints can define a window cut.
            while let Some((next_old, next_new)) =
                changed.next_if(|(a, b)| old.end == a.start && new.end == b.start)
            {
                old.end = next_old.end;
                new.end = next_new.end;
            }
        }
        if !edited.is_valid_range(new.clone()) {
            return None;
        }
        let (lo, hi) = if let Some(previous) = previous {
            if ![old.start, old.end]
                .into_iter()
                .all(|p| text_boundary(previous, p))
                || ![new.start, new.end]
                    .into_iter()
                    .all(|p| text_boundary(edited, p))
            {
                return None;
            }
            (
                utf16_margin(previous, old.start, true)?,
                utf16_margin(previous, old.end, false)?,
            )
        } else {
            (
                old.start.saturating_sub(MARGIN),
                old.end.saturating_add(MARGIN).min(old_len),
            )
        };
        let (first, from, other_from) = if lo == 0 {
            (0, 0, 0)
        } else {
            start_anchor(chunks, side, other, lo, round_lines)?
        };
        let (last, to, other_to) = if hi == old_len {
            (chunks.len(), old_len, other.len())
        } else {
            end_anchor(chunks, side, other, hi, round_lines)?
        };
        let to_new = new.end.checked_add(to.checked_sub(old.end)?)?;
        if let Some(previous) = windows.last_mut()
            && (from <= previous.old.end || other_from <= previous.other.end)
        {
            previous.chunks.end = last;
            previous.old.end = to;
            previous.edited.end = to_new;
            previous.other.end = other_to;
        } else {
            let from_new = new.start.checked_sub(old.start.checked_sub(from)?)?;
            windows.push(Window {
                chunks: first..last,
                old: from..to,
                edited: from_new..to_new,
                other: other_from..other_to,
            });
        }
    }
    Some(windows)
}

// Walk at most MARGIN UTF-16 units from an edit endpoint, not from the
// start of the document. Upstream Text counts a CRLF as one separator.
fn utf16_margin(text: &Text, pos: usize, backwards: bool) -> Option<usize> {
    let raw = text.as_str();
    let mut chars = if backwards {
        raw.get(..pos)?
    } else {
        raw.get(pos..)?
    }
    .chars();
    let mut remaining = MARGIN;
    while remaining != 0 {
        let ch = if backwards {
            chars.next_back()
        } else {
            chars.next()
        };
        let Some(ch) = ch else { break };
        let rest = chars.as_str().len();
        let width = if backwards && ch == '\n' && text.splits_raw_crlf(rest) {
            chars.next_back();
            1
        } else if !backwards && ch == '\r' && text.splits_raw_crlf(text.len() - rest) {
            chars.next();
            1
        } else {
            ch.len_utf16()
        };
        // A native slice cannot represent half of a surrogate pair.
        remaining = remaining.checked_sub(width)?;
    }
    let rest = chars.as_str().len();
    Some(if backwards { rest } else { text.len() - rest })
}

fn text_boundary(text: &Text, pos: usize) -> bool {
    text.is_char_boundary(pos) && !text.splits_raw_crlf(pos)
}

pub(super) fn boundary(text: &str, pos: usize) -> bool {
    text.is_char_boundary(pos) && (pos == 0 || text.as_bytes().get(pos - 1..=pos) != Some(b"\r\n"))
}

fn grouping_windows(
    windows: &[Window],
    chunks: &[Chunk],
    side: Side,
    (edited, other): (&Text, &Text),
    previous: &Text,
    changes: &ChangeDesc,
) -> Option<Vec<(Range<usize>, Range<usize>)>> {
    let mut groups = Vec::with_capacity(windows.len());
    let mut gaps = changes.gaps().peekable();
    let (mut end_old, mut end_edit, mut end_other) = (0, 0, 0);
    for window in windows {
        let edit = line_window(edited, &window.edited)?;
        let peer = line_window(other, &window.other)?;
        let old_start = window
            .old
            .start
            .checked_sub(window.edited.start - edit.start)?;
        let old_end = window.old.end.checked_add(edit.end - window.edited.end)?;
        if edit.start < end_edit || peer.start < end_other {
            // Exact diff windows stay disjoint. Check that the shared line
            // fits in one unchanged gap before comparing its text.
            let old = old_start..end_old;
            let shared = edit.start..end_edit;
            let stable = peer.start..end_other;
            while gaps.next_if(|(gap, _)| gap.end <= old.start).is_some() {}
            let (old_gap, new_gap) = gaps.peek()?;
            if old.is_empty()
                || shared.is_empty()
                || stable.is_empty()
                || old.start < old_gap.start
                || old.end > old_gap.end
                || old.start - old_gap.start != shared.start.checked_sub(new_gap.start)?
                || old.end - old_gap.start != shared.end.checked_sub(new_gap.start)?
                || line_window(previous, &old)? != old
            {
                return None;
            }
            let context = edited.slice_owned(shared)?;
            if previous.slice_owned(old)? != context || other.slice_owned(stable)? != context {
                return None;
            }
        }
        if old_end > previous.len()
            || chunks
                .get(..window.chunks.start)?
                .last()
                .is_some_and(|chunk| {
                    let (a, b) = ranges(chunk, side);
                    a.end > old_start || b.end > peer.start
                })
            || chunks.get(window.chunks.end).is_some_and(|chunk| {
                let (a, b) = ranges(chunk, side);
                a.start < old_end || b.start < peer.end
            })
            || edited.as_str().get(edit.start..window.edited.start)?
                != other.as_str().get(peer.start..window.other.start)?
            || edited.as_str().get(window.edited.end..edit.end)?
                != other.as_str().get(window.other.end..peer.end)?
        {
            return None;
        }
        (end_old, end_edit, end_other) = (old_end, edit.end, peer.end);
        groups.push((edit, peer));
    }
    Some(groups)
}

fn line_window(text: &Text, range: &Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end
        || !text_boundary(text, range.start)
        || !text_boundary(text, range.end)
    {
        return None;
    }
    let start = text.line_at(range.start)?.range.start;
    let end = line_range(text, range.end);
    let end = if range.end == end.start {
        range.end
    } else {
        end.end
    };
    Some(start..end)
}

fn reuse(
    result: &mut Vec<Chunk>,
    chunks: &[Chunk],
    side: Side,
    old_base: usize,
    new_base: usize,
    coalesce: Option<(&Text, &Text)>,
) -> Option<()> {
    let shift = |pos: usize| new_base.checked_add(pos.checked_sub(old_base)?);
    // Only the absolute bounds move. Keep the shared relative change list.
    for mut chunk in chunks.iter().cloned() {
        let range = match side {
            Side::A => &mut chunk.a,
            Side::B => &mut chunk.b,
        };
        *range = shift(range.start)?..shift(range.end)?;
        push(result, chunk, coalesce)?;
    }
    Some(())
}

fn sides<T>(side: Side, a: T, b: T) -> (T, T) {
    match side {
        Side::A => (a, b),
        Side::B => (b, a),
    }
}

fn ranges(chunk: &Chunk, side: Side) -> (&Range<usize>, &Range<usize>) {
    sides(side, &chunk.a, &chunk.b)
}

fn start_anchor(
    chunks: &[Chunk],
    side: Side,
    other: &Text,
    pos: usize,
    round_lines: bool,
) -> Option<(usize, usize, usize)> {
    let index = chunks.partition_point(|chunk| {
        let end = ranges(chunk, side).0.end;
        end < pos || (!round_lines && end == pos)
    });
    if let Some(chunk) = chunks.get(index) {
        let (edit, stable) = ranges(chunk, side);
        if edit.start <= pos {
            return Some((index, edit.start, stable.start));
        }
    }
    let other_pos = corresponding(chunks, side, index, pos)?;
    if !round_lines {
        return Some((index, pos, other_pos));
    }
    let other_start = anchor_line(other, other_pos)?.start;
    Some((
        index,
        pos.checked_sub(other_pos - other_start)?,
        other_start,
    ))
}

fn end_anchor(
    chunks: &[Chunk],
    side: Side,
    other: &Text,
    pos: usize,
    round_lines: bool,
) -> Option<(usize, usize, usize)> {
    let index = chunks.partition_point(|chunk| ranges(chunk, side).0.start <= pos);
    if index > 0 {
        let (edit, stable) = ranges(&chunks[index - 1], side);
        if edit.end >= pos {
            return Some((index, edit.end, stable.end));
        }
    }
    let other_pos = corresponding(chunks, side, index, pos)?;
    if !round_lines {
        return Some((index, pos, other_pos));
    }
    let line = anchor_line(other, other_pos)?;
    let other_end = if other_pos == line.start {
        other_pos
    } else {
        line.end
    };
    Some((index, pos.checked_add(other_end - other_pos)?, other_end))
}

fn anchor_line(text: &Text, pos: usize) -> Option<Range<usize>> {
    // A byte margin may land inside a scalar. Round from the containing line.
    (pos <= text.len()).then(|| line_range(text, text.as_str().floor_char_boundary(pos)))
}

fn corresponding(chunks: &[Chunk], side: Side, index: usize, pos: usize) -> Option<usize> {
    if index == 0 {
        Some(pos)
    } else {
        let (edit, other) = ranges(&chunks[index - 1], side);
        other.end.checked_add(pos.checked_sub(edit.end)?)
    }
}

fn push(chunks: &mut Vec<Chunk>, chunk: Chunk, coalesce: Option<(&Text, &Text)>) -> Option<()> {
    if let Some(previous) = chunks.last()
        && (previous.a.end > chunk.a.start || previous.b.end > chunk.b.start)
    {
        return None;
    }
    if let Some(docs) = coalesce
        && let Some(previous) = chunks.last_mut()
        && near(previous, chunk.a.start, chunk.b.start, docs)
    {
        let (off_a, off_b) = (
            chunk.a.start - previous.a.start,
            chunk.b.start - previous.b.start,
        );
        Arc::make_mut(&mut previous.changes).extend(chunk.changes().iter().map(|change| {
            DiffChange {
                a: offset(&change.a, off_a),
                b: offset(&change.b, off_b),
            }
        }));
        previous.a.end = chunk.a.end;
        previous.b.end = chunk.b.end;
        previous.terminal_line = chunk.terminal_line;
        previous.precise &= chunk.precise;
    } else {
        chunks.push(chunk);
    }
    Some(())
}
