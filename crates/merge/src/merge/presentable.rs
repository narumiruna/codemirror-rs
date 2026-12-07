use std::ops::Range;

use super::{DiffChange, Input, merge_adjacent, shift_left, shift_right};

pub(super) fn make_presentable<I: Input>(changes: &mut Vec<DiffChange>, input_a: &I, input_b: &I) {
    checked_presentable(changes, input_a, input_b)
        .expect("ordered search ranges with matching gaps");
}

/// Overrides can omit mismatches. Check every derived B endpoint before
/// indexing; the stock presentation algorithm takes its context from A.
pub(super) fn checked_presentable<I: Input>(
    changes: &mut Vec<DiffChange>,
    input_a: &I,
    input_b: &I,
) -> Option<()> {
    let (a, b) = (input_a.symbols(), input_b.symbols());
    let mut prev = 0;
    for i in 0..changes.len() {
        let next = changes.get(i + 1).map_or(a.len(), |ch| ch.a.start);
        let ch = &mut changes[i];
        let (len_a, len_b) = (ch.a.len(), ch.b.len());
        let (raw_start, raw_end) = (ch.a.start, ch.a.end);
        if (len_a != 0 && len_b != 0) || !short_edit(input_a, &ch.a) || !short_edit(input_b, &ch.b)
        {
            let mut before = word_before(input_a, ch.a.start, prev);
            let mut after = word_after(input_a, ch.a.end, next);
            if (len_a == 0 || len_b == 0) && before != 0 && after != 0 {
                let changed = if len_a == 0 {
                    &b[ch.b.clone()]
                } else {
                    &a[ch.a.clone()]
                };
                if changed.len() > before && changed.ends_with(&a[ch.a.start - before..ch.a.start])
                {
                    ch.b.start.checked_sub(before)?;
                    shift_left(ch, before);
                    before = 0;
                    after = word_after(input_a, ch.a.end, next);
                } else if changed.len() > after
                    && changed.starts_with(&a[ch.a.end..ch.a.end + after])
                {
                    if after > b.len() - ch.b.end {
                        return None;
                    }
                    shift_right(ch, after);
                    after = 0;
                    before = word_before(input_a, ch.a.start, prev);
                }
            }
            if before != 0 || after != 0 {
                ch.a = ch.a.start - before..ch.a.end + after;
                if after > b.len() - ch.b.end {
                    return None;
                }
                ch.b = ch.b.start.checked_sub(before)?..ch.b.end + after;
            } else if len_a == 0 || len_b == 0 {
                let (input, range) = if len_a == 0 {
                    (input_b, &ch.b)
                } else {
                    (input_a, &ch.a)
                };
                let text = input.symbols();
                let changed = &text[range.clone()];
                if let Some(first_lf) = changed.iter().position(|c| *c == I::LF) {
                    // Do not shift past the CR of a recorded CRLF separator.
                    let first = first_lf
                        - usize::from(
                            first_lf > 0 && input.is_recorded_crlf(range.start + first_lf),
                        );
                    let last = changed.iter().rposition(|c| *c == I::LF).unwrap();
                    let tail = changed.len() - last - 1;
                    // Word alignment can move the edit, but it does not
                    // increase the context available for line alignment.
                    if first <= next - ch.a.end
                        && text.get(range.end..range.end + first) == Some(&changed[..first])
                        && (ch.a.end >= raw_end
                            || input_a.logical_size(ch.a.end..ch.a.end + first)
                                <= input_a.logical_size(raw_end..next))
                    {
                        if first > b.len() - ch.b.end {
                            return None;
                        }
                        shift_right(ch, first);
                    } else if tail <= ch.a.start - prev
                        && tail <= range.start
                        && changed[last + 1..] == text[range.start - tail..range.start]
                        && (ch.a.start <= raw_start
                            || input_a.logical_size(ch.a.start - tail..ch.a.start)
                                <= input_a.logical_size(prev..raw_start))
                    {
                        ch.b.start.checked_sub(tail)?;
                        shift_left(ch, tail);
                    }
                }
            }
        }
        prev = ch.a.end;
    }
    merge_adjacent(changes, |previous, next| {
        short_gap(input_a, previous.a.end, next.a.start)
            && short_gap(input_b, previous.b.end, next.b.start)
    });
    Some(())
}

fn short_edit<I: Input>(input: &I, range: &Range<usize>) -> bool {
    // At most six scalars can fit in three logical UTF-16 units.
    range.len() <= 6 && input.logical_size(range.clone()) <= 3
}

fn short_gap<I: Input>(input: &I, from: usize, to: usize) -> bool {
    from >= to || (to - from <= 2 && input.utf16_at(to) - input.utf16_at(from) <= 2)
}

pub(in crate::merge) fn word(c: char) -> bool {
    // Match the ASCII test in the pinned implementation, including its lower
    // bound for digits. The Unicode test uses alphabetic and number categories.
    c.is_ascii_alphabetic() || ('1'..='9').contains(&c) || c >= '\u{c0}' && c.is_alphanumeric()
}

pub(super) fn word_before<I: Input>(input: &I, pos: usize, limit: usize) -> usize {
    if input.word_after(pos) == 0 {
        return 0;
    }
    let mut cursor = pos;
    for _ in 0..8 {
        let width = input.word_before(cursor);
        if width == 0 || width > cursor - limit {
            return pos - cursor;
        }
        cursor -= width;
    }
    0
}

pub(super) fn word_after<I: Input>(input: &I, pos: usize, limit: usize) -> usize {
    if input.word_before(pos) == 0 {
        return 0;
    }
    let mut cursor = pos;
    for _ in 0..8 {
        let width = input.word_after(cursor);
        if width == 0 || width > limit - cursor {
            return cursor - pos;
        }
        cursor += width;
    }
    0
}
