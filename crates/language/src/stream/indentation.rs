//! Indentation replay shared by complete documents and viewport prefixes.

use std::sync::atomic::{AtomicUsize, Ordering};

use codemirror_state::{Assoc, Text};
use codemirror_stream_parser::{StreamParser, StringStream, TokenizeError, read_token};

use crate::{IndentContext, IndentOptions, indent::indent_text};

use super::{StreamLanguage, StreamSettings};

const MAX_INDENT_SCAN_DISTANCE: usize = 10_000;
pub(super) const NO_OVERRIDE_ORIGIN: usize = usize::MAX;

pub(super) struct IndentReplay<'a, M: StreamParser> {
    pub language: &'a StreamLanguage<M>,
    pub text: &'a Text,
    pub lines: &'a Text,
    pub settings: StreamSettings,
    pub indented_from: &'a AtomicUsize,
}

impl<'a, M: StreamParser> IndentReplay<'a, M> {
    pub fn at(
        &self,
        position: usize,
        options: IndentOptions<'_>,
        checkpoint: impl FnOnce(usize) -> (usize, Option<&'a M::State>),
    ) -> Result<Option<i128>, TokenizeError> {
        let Some(context) = IndentContext::new(self.text, position, self.settings, options) else {
            return Ok(None);
        };
        let lines = self.lines;
        let context = context.with_lines(lines);
        let mode = &self.language.mode;
        let override_indentation = options.override_indentation;
        let origin = override_indentation.and_then(|_| {
            let start = self.indented_from.load(Ordering::Relaxed);
            (start != NO_OVERRIDE_ORIGIN
                && !indent_distance_exceeds(lines, start, position, MAX_INDENT_SCAN_DISTANCE))
            .then_some(start)
        });
        let (scan_start, saved) = checkpoint(origin.unwrap_or(position));
        // The pin resumes one UTF-16 unit after a saved chunk.
        if indent_distance_exceeds(
            lines,
            scan_start,
            position,
            MAX_INDENT_SCAN_DISTANCE + usize::from(scan_start != 0),
        ) {
            return Ok(None);
        }
        let start = if scan_start == 0 || scan_start == lines.len() {
            scan_start
        } else {
            resume_after_chunk(lines, scan_start)
        };
        let mut state = match saved {
            Some(saved) => mode.copy_state(saved),
            None => mode.start_state(self.settings.indent_unit),
        };
        if start < position {
            let mut line = lines.line_at(start).unwrap();
            while line.range.start < position {
                let from = line.range.start;
                if line.text.is_empty() {
                    mode.blank_line(&mut state, self.settings.indent_unit);
                } else {
                    let mut stream = StringStream::new(
                        line.text,
                        self.settings.tab_size,
                        self.settings.indent_unit,
                    );
                    if let Some(column) = override_indentation.and_then(|get| get(from)) {
                        stream = stream.with_indentation_override(column);
                    }
                    let limit = position.min(line.range.end) - from;
                    while stream.pos() < limit {
                        read_token(mode, &mut state, from, &mut stream)?;
                    }
                }
                if position <= line.range.end {
                    break;
                }
                line = lines.line(line.number + 1).unwrap();
            }
        }
        let line = context.line_at(position, Assoc::After).unwrap();
        if override_indentation.is_some() && origin.is_none() {
            self.indented_from
                .store(line.range.start, Ordering::Relaxed);
        }
        let text = indent_text(line.text);
        Ok(match &self.language.indent {
            Some(indent) => indent(mode, &state, text, &context).map(|n| n as i128),
            None => mode.indent_signed(&state, text, self.settings.indent_unit),
        })
    }
}

pub(super) fn applied_column(raw: i128) -> usize {
    raw.clamp(0, usize::MAX as i128) as usize
}

fn indent_distance_exceeds(text: &Text, start: usize, end: usize, mut limit: usize) -> bool {
    if end.saturating_sub(start) <= limit {
        return false;
    }
    let end = end - usize::from(text.splits_raw_crlf(end));
    let mut cursor = text.cursor_range(start, end).unwrap();
    while let Some(segment) = cursor.next() {
        let units = if cursor.line_break() {
            1
        } else {
            segment.encode_utf16().take(limit + 1).count()
        };
        let Some(remaining) = limit.checked_sub(units) else {
            return true;
        };
        limit = remaining;
    }
    false
}

// If the extra unit lands inside a supplementary scalar, all representable
// probes after the boundary still replay its whole line.
fn resume_after_chunk(text: &Text, start: usize) -> usize {
    let line = text.line_at(start).unwrap();
    match line.text[start - line.range.start..].chars().next() {
        Some(ch) if ch.len_utf16() == 1 => start + ch.len_utf8(),
        Some(_) => start,
        None => text.line(line.number + 1).unwrap().range.start,
    }
}
