use super::{DiffChange, Input, merge_adjacent, shift_left, shift_right};

pub(super) fn make_presentable(
    changes: &mut Vec<DiffChange>,
    input_a: &Input<'_>,
    b: &[char],
    logical_crlf: bool,
) {
    let a = input_a.chars.as_slice();
    let mut prev = 0;
    for i in 0..changes.len() {
        let next = changes.get(i + 1).map_or(a.len(), |ch| ch.a.start);
        let ch = &mut changes[i];
        let (len_a, len_b) = (ch.a.len(), ch.b.len());
        let (raw_start, raw_end) = (ch.a.start, ch.a.end);
        if (len_a != 0 && len_b != 0)
            || !short_edit(&a[ch.a.clone()], logical_crlf)
            || !short_edit(&b[ch.b.clone()], logical_crlf)
        {
            let mut before = word_before(a, ch.a.start, prev);
            let mut after = word_after(a, ch.a.end, next);
            if (len_a == 0 || len_b == 0) && before != 0 && after != 0 {
                let changed = if len_a == 0 {
                    &b[ch.b.clone()]
                } else {
                    &a[ch.a.clone()]
                };
                if changed.len() > before && changed.ends_with(&a[ch.a.start - before..ch.a.start])
                {
                    shift_left(ch, before);
                    before = 0;
                    after = word_after(a, ch.a.end, next);
                } else if changed.len() > after
                    && changed.starts_with(&a[ch.a.end..ch.a.end + after])
                {
                    shift_right(ch, after);
                    after = 0;
                    before = word_before(a, ch.a.start, prev);
                }
            }
            if before != 0 || after != 0 {
                ch.a = ch.a.start - before..ch.a.end + after;
                ch.b = ch.b.start - before..ch.b.end + after;
            } else if len_a == 0 || len_b == 0 {
                let (text, range) = if len_a == 0 { (b, &ch.b) } else { (a, &ch.a) };
                let changed = &text[range.clone()];
                if let Some(first_lf) = changed.iter().position(|&c| c == '\n') {
                    // A CRLF is one document break. Do not shift a pure edit
                    // by its CR when the edit already starts at the break.
                    let first = first_lf
                        - usize::from(
                            logical_crlf && first_lf > 0 && changed[first_lf - 1] == '\r',
                        );
                    let last = changed.iter().rposition(|&c| c == '\n').unwrap();
                    let tail = changed.len() - last - 1;
                    // Word alignment can move the edit, but it does not
                    // increase the context available for line alignment.
                    if first <= next - ch.a.end
                        && changed[..first] == text[range.end..range.end + first]
                        && (ch.a.end >= raw_end
                            || input_a.logical_size(ch.a.end..ch.a.end + first)
                                <= input_a.logical_size(raw_end..next))
                    {
                        shift_right(ch, first);
                    } else if tail <= ch.a.start - prev
                        && changed[last + 1..] == text[range.start - tail..range.start]
                        && (ch.a.start <= raw_start
                            || input_a.logical_size(ch.a.start - tail..ch.a.start)
                                <= input_a.logical_size(prev..raw_start))
                    {
                        shift_left(ch, tail);
                    }
                }
            }
        }
        prev = ch.a.end;
    }
    merge_adjacent(changes, |previous, next| {
        short_gap(a, previous.a.end, next.a.start) && short_gap(b, previous.b.end, next.b.start)
    });
}

fn short_edit(text: &[char], logical_crlf: bool) -> bool {
    if !logical_crlf {
        return within_units(text, 3);
    }
    // At most six scalars can fit in three logical UTF-16 units.
    text.len() <= 6 && {
        let units = text.iter().map(|ch| ch.len_utf16()).sum::<usize>();
        let crlfs = text.windows(2).filter(|pair| *pair == ['\r', '\n']).count();
        units - crlfs <= 3
    }
}

fn short_gap(text: &[char], from: usize, to: usize) -> bool {
    from >= to || within_units(&text[from..to], 2)
}

fn within_units(text: &[char], max: usize) -> bool {
    text.len() <= max && text.iter().map(|ch| ch.len_utf16()).sum::<usize>() <= max
}

fn word(c: char) -> bool {
    // Match the ASCII test in the pinned implementation, including its lower
    // bound for digits. The Unicode test uses alphabetic and number categories.
    c.is_ascii_alphabetic() || ('1'..='9').contains(&c) || c >= '\u{c0}' && c.is_alphanumeric()
}

fn word_before(text: &[char], pos: usize, limit: usize) -> usize {
    if !text.get(pos).is_some_and(|&c| word(c)) {
        return 0;
    }
    let count = text[limit..pos]
        .iter()
        .rev()
        .take(8)
        .take_while(|&&c| word(c))
        .count();
    if count == 8 { 0 } else { count }
}

fn word_after(text: &[char], pos: usize, limit: usize) -> usize {
    if pos == 0 || !word(text[pos - 1]) {
        return 0;
    }
    let count = text[pos..limit]
        .iter()
        .take(8)
        .take_while(|&&c| word(c))
        .count();
    if count == 8 { 0 } else { count }
}
