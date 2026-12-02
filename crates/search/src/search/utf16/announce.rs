//! Lossless announcement text from Search 6.7.3.

use std::ops::Range;

use codemirror_state::{
    EditError,
    utf16::{EditorState, StateEffect},
};

pub use codemirror_view::view::utf16::ANNOUNCE;

const MARGIN: usize = 30;

pub(super) fn matched(state: &EditorState, range: &Range<usize>) -> Result<StateEffect, EditError> {
    let text = state.text();
    let first = text.line_at(range.start).expect("match in the document");
    let last = text.line_at(range.end).expect("match in the document");
    let start = first.range.start.max(range.start.saturating_sub(MARGIN));
    let end = last.range.end.min(range.end.saturating_add(MARGIN));
    // Bound the logical range before rendering: only stored breaks use the
    // configured separator. The subsequent trim sees the rendered units.
    let excerpt = state.slice_doc(start..end)?;
    let mut excerpt = excerpt.as_slice();
    if start != first.range.start
        && let Some(i) = excerpt
            .iter()
            .take(MARGIN)
            .enumerate()
            .find_map(|(i, &unit)| {
                (is_break(unit) && !excerpt.get(i + 1).copied().is_some_and(is_break)).then_some(i)
            })
    {
        excerpt = &excerpt[i..];
    }
    // The suffix scan excludes the unit exactly 30 units from the end.
    if end != last.range.end
        && let Some(i) = excerpt
            .iter()
            .enumerate()
            .rev()
            .take(MARGIN - 1)
            .find_map(|(i, &unit)| {
                let previous = i.checked_sub(1).and_then(|i| excerpt.get(i));
                (is_break(unit) && !previous.copied().is_some_and(is_break)).then_some(i)
            })
    {
        excerpt = &excerpt[..i];
    }
    let mut output = state.phrase(&units("current match"), &[]);
    output.extend(". ".encode_utf16());
    output.extend_from_slice(excerpt);
    output.push(b' ' as u16);
    output.extend(state.phrase(&units("on line"), &[]));
    output.extend(format!(" {}.", first.number).encode_utf16());
    Ok(ANNOUNCE.of(output))
}

fn is_break(unit: u16) -> bool {
    // JavaScript's \s, not Unicode White_Space (which includes NEL and omits BOM).
    matches!(unit, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a |
        0x2028..=0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
        || (unit <= 0x7f && b".,:;?!".contains(&(unit as u8)))
}

pub(super) fn replaced(state: &EditorState, at: usize) -> StateEffect {
    let line = state
        .text()
        .line_at(at)
        .expect("match in the document")
        .number;
    number_effect(state, "replaced match on line $", line)
}

pub(super) fn replaced_all(state: &EditorState, count: usize) -> StateEffect {
    number_effect(state, "replaced $ matches", count)
}

fn number_effect(state: &EditorState, key: &str, number: usize) -> StateEffect {
    let mut output = state.phrase(&units(key), &[&units(&number.to_string())]);
    output.push(b'.' as u16);
    ANNOUNCE.of(output)
}

fn units(phrase: &str) -> Vec<u16> {
    phrase.encode_utf16().collect()
}
