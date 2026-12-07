//! Adapter for a lexer that consumes UTF-16 units. Never advance a byte
//! cursor to an estimated boundary. A split token can join its neighbor only
//! when their styles agree and the mode permits merging.

use codemirror_stream_parser::StringStream;
use std::borrow::Cow;

/// Decode a scanner spelling for a scalar word table. A lone surrogate cannot
/// equal any Rust string, including one containing the private scanner scalar.
pub(super) fn scalar_word(word: &str, encoded: bool) -> Option<Cow<'_, str>> {
    if !encoded || !word.chars().any(|ch| ch as u32 > 0xffff) {
        return Some(Cow::Borrowed(word));
    }
    String::from_utf16(
        &word
            .chars()
            .map(super::unit_document::line::decode)
            .collect::<Vec<_>>(),
    )
    .ok()
    .map(Cow::Owned)
}

/// Run the unit scanner at the original line offset. Preserve its state changes
/// when equal styles join. Never expose a byte token with a rounded endpoint.
pub(super) fn projected_byte_token<S: PartialEq>(
    s: &mut StringStream<'_>,
    mut step: impl FnMut(&mut StringStream<'_>) -> S,
) -> Option<S> {
    let line = s.encoded_line();
    let start = s.unit_position();
    let mut projected = line
        .stream(s.tab_size(), s.indent_unit())
        .with_indentation_override(s.indentation());
    let (bytes, style) = coalesce(
        &s.line()[s.pos()..],
        |_| true,
        |at| {
            let pos = start + at;
            projected.set_pos(line.byte(pos)).unwrap();
            projected.start_token();
            let style = step(&mut projected);
            (line.unit(projected.pos()).saturating_sub(pos), style)
        },
    )?;
    s.set_pos(s.pos() + bytes).unwrap();
    Some(style)
}

#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Ascii(&'a str),
    Units(&'a [u16]),
}

impl Input<'_> {
    pub(super) fn len(self) -> usize {
        match self {
            Self::Ascii(s) => s.len(),
            Self::Units(s) => s.len(),
        }
    }
}

pub(super) fn byte_token<S: PartialEq>(
    tail: &str,
    may_join: impl Fn(&S) -> bool,
    mut step: impl FnMut(Input<'_>, bool) -> (usize, S),
) -> Option<(usize, S)> {
    if tail.is_ascii() {
        let (end, style) = step(Input::Ascii(tail), true);
        return (end <= tail.len()).then_some((end, style));
    }
    let units: Vec<_> = tail.encode_utf16().collect();
    coalesce(tail, may_join, |at| {
        step(Input::Units(&units[at..]), at == 0)
    })
}

pub(super) fn coalesce<S: PartialEq>(
    tail: &str,
    may_join: impl Fn(&S) -> bool,
    mut step: impl FnMut(usize) -> (usize, S),
) -> Option<(usize, S)> {
    let (mut end, style) = step(0);
    let mut bytes = 0;
    let mut boundary = 0;
    let mut chars = tail.chars();
    loop {
        while boundary < end {
            let ch = chars.next()?;
            boundary += ch.len_utf16();
            bytes += ch.len_utf8();
        }
        if end == boundary {
            return Some((bytes, style));
        }
        let (len, next) = (0..10).map(|_| step(end)).find(|(len, _)| *len != 0)?;
        if next != style || !may_join(&style) {
            return None;
        }
        end += len;
    }
}
