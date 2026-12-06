use std::{fmt, iter::FusedIterator, ops::Range};

use codemirror_state::utf16::Text;

use crate::SearchError;

mod pattern;
mod thompson;

const FIRST_CHUNK: usize = 5000;
const CHUNK_MARGIN: usize = 10;

pub(super) fn is_supported(pattern: &[u16], ignore_case: bool) -> bool {
    pattern::compile(pattern, ignore_case).is_ok()
}

/// A regex match in document units. Index zero is the full match. An unset
/// capture is `None`, not an empty vector. Named groups use their numbered
/// slots. Stored breaks in a capture are LF.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegExpMatch {
    pub range: Range<usize>,
    pub captures: Vec<Option<Vec<u16>>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegExpError {
    InvalidRange,
    Pattern(SearchError),
}

impl fmt::Display for RegExpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRange => f.write_str("search range is not a valid UTF-16 unit range"),
            Self::Pattern(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RegExpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pattern(error) => Some(error),
            Self::InvalidRange => None,
        }
    }
}

/// Iterate over exact, non-overlapping unit matches using a subset of
/// ECMAScript regex syntax. Search always uses Unicode and multiline anchor
/// flags (`mu`, or `miu` for ignore-case). Pass a raw pattern, without slash
/// delimiters or flags. Compilers can reject valid patterns based on static
/// work limits.
///
/// Supported `*`, `+`, and `{n,}` use an ordered Thompson matcher. It accepts
/// literals, dot, classes and shorthand sets, anchors, word boundaries,
/// alternation, numbered and named captures, and noncapturing groups with or
/// without scoped flags. A required iteration can match empty text. Once the
/// minimum count is met, each additional iteration must consume input.
/// Skipping an optional iteration keeps the captures from the last successful
/// iteration. Captures inside the body are cleared on entry to each iteration.
/// Repeated Unicode property atoms support all ECMAScript `General_Category`,
/// `Script`, and `Script_Extensions` values and binary code-point properties.
/// These sets use Unicode 17.0 and accept exact ECMAScript aliases and `\P`
/// complements. Search does not use `v` mode, so string-valued properties such
/// as `RGI_Emoji` are invalid. Lookaround and backreferences are not supported
/// in the ordered matcher. Each execution visits an instruction at most once
/// per input position. Repeated executions can revisit the input.
///
/// Patterns with `\B` can return empty matches inside a surrogate pair. In
/// the bounded tier, negative lookaround can do this too. The generated
/// bounded program must still fit its work limits.
/// Bounded numbered and named backreferences cannot copy part of a pair. A reference
/// to an enclosing capture matches empty text, even inside a pair. Other
/// references fail inside a pair, even if their capture is empty or unset.
/// Other references inside captures require all target slots to be closed
/// before the reference in the source. Both patterns, before and after the
/// compiler rewrites references, must fit the work limits.
/// Unicode tables and other syntax depend on the backend.
///
/// As in Search 6.7.3, the raw pattern chooses between two kinds of input
/// windows. Patterns containing `\s`, `\W`, `\D`, `\n`, `\r`, a literal LF or
/// CR, or `[^` use growing windows beginning at the requested start. Other
/// patterns use stored lines, retaining the prefix on the first line and
/// cutting the final line at the requested end. CR and LF in line content
/// remain visible to the regex. The cursor copies one such window as units.
/// A growing window can reach the end of a stored line past the requested
/// end. As in Search 6.7.3, this can return a match past the requested end
/// (but never past the document end).
///
/// A right cut can expose an unpaired high surrogate. Scan starts and
/// post-match positions skip runs of low surrogates, even lone ones, as in
/// Search 6.7.3. This does not change the input seen by assertions or round
/// the ranges of matches. No whole-word filtering or candidate test is applied.
pub struct RegExpCursor<'a> {
    text: &'a Text,
    regex: pattern::UnitRegex,
    multiline: bool,
    limit: usize,
    origin: usize,
    position: usize,
    last_end: Option<usize>,
    input: Vec<u16>,
    done: bool,
}

impl<'a> RegExpCursor<'a> {
    /// Search the whole document, case-sensitively.
    ///
    /// # Errors
    ///
    /// Return [`RegExpError::Pattern`] for invalid or unsupported patterns.
    pub fn new(text: &'a Text, pattern: &[u16]) -> Result<Self, RegExpError> {
        Self::in_range(text, pattern, 0..text.len(), false)
    }

    /// Search a unit range. Either endpoint can lie inside a surrogate pair.
    ///
    /// # Errors
    ///
    /// Return [`RegExpError::InvalidRange`] for a reversed or out-of-bounds
    /// range, and [`RegExpError::Pattern`] for invalid or unsupported patterns.
    pub fn in_range(
        text: &'a Text,
        pattern: &[u16],
        range: Range<usize>,
        ignore_case: bool,
    ) -> Result<Self, RegExpError> {
        if range.start > range.end || range.end > text.len() {
            return Err(RegExpError::InvalidRange);
        }
        let regex = pattern::compile(pattern, ignore_case).map_err(RegExpError::Pattern)?;
        let mut cursor = Self {
            text,
            regex,
            multiline: pattern::uses_multiline_window(pattern),
            limit: 0,
            origin: 0,
            position: 0,
            last_end: None,
            input: Vec::new(),
            done: false,
        };
        cursor.restart(range);
        Ok(cursor)
    }

    // Command windows always use validated endpoints within this document.
    pub(super) fn restart(&mut self, range: Range<usize>) {
        self.limit = range.end;
        self.origin = range.start;
        self.position = skip_low_surrogates(self.text, range.start);
        self.last_end = None;
        self.input.clear();
        self.done = false;
        if self.multiline {
            self.grow_chunk(FIRST_CHUNK);
        } else {
            let line = self.text.line_at(range.start).expect("valid scan start");
            self.set_line(line.range);
        }
    }

    fn input_end(&self) -> usize {
        self.origin + self.input.len()
    }

    fn set_line(&mut self, range: Range<usize>) {
        self.origin = range.start;
        self.input.clear();
        self.input.extend(
            self.text
                .iter_units(range.start..range.end.min(self.limit))
                .expect("valid line range"),
        );
    }

    fn advance_line(&mut self) -> bool {
        let end = self.input_end();
        if end >= self.limit {
            return false;
        }
        let line = self.text.line_at(end + 1).expect("valid next line start");
        self.set_line(line.range);
        true
    }

    fn grow_chunk(&mut self, units: usize) {
        let cut = self.origin.saturating_add(units);
        let end = if cut < self.limit {
            self.text.line_at(cut).expect("valid chunk cut").range.end
        } else {
            self.limit
        };
        // The nominal cut can be inside the last line before `limit`, in
        // which case the window goes all the way to that line's end. The
        // following growth step then cuts it back to `limit`.
        let previous_end = self.input_end();
        if end < previous_end {
            self.input.truncate(end - self.origin);
        } else {
            self.input.extend(
                self.text
                    .iter_units(previous_end..end)
                    .expect("valid chunk extension"),
            );
        }
    }

    fn exec(&self, mut offset: usize) -> Option<UnitMatch> {
        if offset > self.input.len() {
            return None;
        }
        // The multiline empty-match retry adds one *unit*, not one code
        // point. JS exec in Unicode mode restarts at the lead of a pair
        // when lastIndex is inside it. The main cursor position is unchanged.
        if offset > 0
            && self.input.get(offset).is_some_and(|&unit| is_low(unit))
            && matches!(self.input[offset - 1], 0xd800..=0xdbff)
        {
            offset -= 1;
        }
        self.regex.find_from(&self.input, offset)
    }

    fn result(&self, matched: UnitMatch) -> RegExpMatch {
        RegExpMatch {
            range: self.origin + matched.range.start..self.origin + matched.range.end,
            captures: std::iter::once(Some(matched.range))
                .chain(matched.captures)
                .map(|range| range.map(|range| self.input[range].to_vec()))
                .collect(),
        }
    }

    fn resume_after(&mut self, matched: &UnitMatch) {
        let next = self.origin + matched.range.end + usize::from(matched.range.is_empty());
        self.position = skip_low_surrogates(self.text, next);
    }

    fn next_linewise(
        &mut self,
        accept: &mut impl FnMut(&[u16], usize, Range<usize>) -> bool,
    ) -> Option<RegExpMatch> {
        let mut offset = self.position.saturating_sub(self.origin);
        while !self.done && self.position <= self.limit {
            if let Some(matched) = self.exec(offset) {
                let from = self.origin + matched.range.start;
                let eligible =
                    !matched.range.is_empty() || self.last_end.is_none_or(|end| from > end);
                self.resume_after(&matched);
                let at_line_end = matched.range.start == self.input.len();
                let hit = (eligible && accept(&self.input, self.origin, matched.range.clone()))
                    .then(|| self.result(matched));
                if at_line_end && !self.advance_line() {
                    self.done = true;
                }
                if let Some(hit) = hit {
                    self.last_end = Some(hit.range.end);
                    return Some(hit);
                }
                offset = self.position.saturating_sub(self.origin);
            } else if self.advance_line() {
                // The upstream miss path tries the new line at zero. Unlike
                // the constructor and post-match step, it does not skip lows.
                offset = 0;
            } else {
                break;
            }
        }
        None
    }

    fn next_multiline(
        &mut self,
        accept: &mut impl FnMut(&[u16], usize, Range<usize>) -> bool,
    ) -> Option<RegExpMatch> {
        loop {
            let offset = self.position - self.origin;
            let mut candidate = self.exec(offset);
            if candidate
                .as_ref()
                .is_some_and(|m| m.range == (offset..offset))
            {
                candidate = self.exec(offset + 1);
            }
            let end = self.input_end();
            if let Some(matched) = candidate
                && (end >= self.limit || self.input.len() - matched.range.end >= CHUNK_MARGIN)
            {
                self.resume_after(&matched);
                if accept(&self.input, self.origin, matched.range.clone()) {
                    return Some(self.result(matched));
                }
                continue;
            }
            if end == self.limit {
                return None;
            }
            self.grow_chunk(self.input.len().saturating_mul(2));
        }
    }

    pub(super) fn next_filtered(
        &mut self,
        mut accept: impl FnMut(&[u16], usize, Range<usize>) -> bool,
    ) -> Option<RegExpMatch> {
        if self.done {
            return None;
        }
        let hit = if self.multiline {
            self.next_multiline(&mut accept)
        } else {
            self.next_linewise(&mut accept)
        };
        self.done |= hit.is_none();
        hit
    }
}

impl Iterator for RegExpCursor<'_> {
    type Item = RegExpMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_filtered(|_, _, _| true)
    }
}

impl FusedIterator for RegExpCursor<'_> {}

struct UnitMatch {
    range: Range<usize>,
    captures: Vec<Option<Range<usize>>>,
}

fn is_low(unit: u16) -> bool {
    matches!(unit, 0xdc00..=0xdfff)
}

fn skip_low_surrogates(text: &Text, at: usize) -> usize {
    if at >= text.len() {
        return at;
    }
    // A stored line break reads as LF, so this cannot skip into another line.
    at + text
        .iter_units(at..text.len())
        .expect("valid scan position")
        .take_while(|&unit| is_low(unit))
        .count()
}
