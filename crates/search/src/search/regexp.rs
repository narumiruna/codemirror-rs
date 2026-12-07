mod bounded;
mod translate;
mod window;

pub(super) use bounded::{MAX_PATTERN_BYTES, compile_utf16};
pub(super) use translate::{CaptureNames, ScopedModifiers, capture_name, scoped_modifiers};

use super::{
    CursorOptions, SearchError, SearchLines, SearchMatch, check_range,
    filter::MatchFilter,
    take_units,
    utf16::regexp::{self as units, UnitRegex, Window},
    utf16::{RegExpError, RegExpExec},
};
use crate::{Text, line_projection::NormalizedInput};
use std::{borrow::Cow, fmt, iter::FusedIterator, ops::Range};

const FIRST_CHUNK_UNITS: usize = 5000;
const CHUNK_END_MARGIN_UNITS: usize = 10;
const LOGICAL_BREAKS: [char; 2] = ['\r', '\n'];

#[derive(Clone)]
pub(super) struct RegExpPattern {
    matcher: UnitRegex,
    multiline: bool,
}

impl fmt::Debug for RegExpPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegExpPattern")
            .field("multiline", &self.multiline)
            .finish_non_exhaustive()
    }
}

impl RegExpPattern {
    pub(super) fn new(pattern: &str, ignore_case: bool) -> Result<Self, SearchError> {
        let raw: Vec<_> = pattern.encode_utf16().collect();
        let matcher = units::compile(&raw, ignore_case).map_err(|err| match err {
            RegExpError::Pattern(err) => err,
            err => SearchError::RegExpExecution(err.to_string()),
        })?;
        Ok(Self {
            matcher,
            multiline: units::uses_multiline_window(&raw),
        })
    }
    pub(super) fn is_multiline(&self) -> bool {
        self.multiline
    }
}

type CandidateTest<'a> = dyn FnMut(&SearchMatch<'a>, &'a str, usize) -> bool + Send + Sync + 'a;

/// ECMAScript search over native text. The matcher sees UTF-16 units, but
/// the public match and every participating capture must have scalar-aligned
/// endpoints. Unrepresentable candidates advance the scan without running
/// caller tests or generating edits. Captures borrow the original UTF-8 bytes.
/// Linewise windows retain the line prefix. A growing multiline window can
/// reach the end of a line past the requested end, as in Search 6.7.3.
/// Use [`Self::try_next`] to distinguish VM exhaustion from the end of the scan.
pub struct RegExpCursor<'a> {
    text: &'a Text,
    source: &'a str,
    pattern: RegExpPattern,
    limit: usize,
    input: Range<usize>,
    lines: SearchLines,
    width_source: Option<Text>,
    projected: Option<NormalizedInput<'a>>,
    units: Box<window::Input>,
    window: Window,
    split_left: bool,
    split_right: bool,
    next_line: Option<usize>,
    position: Option<usize>,
    last_end: Option<usize>,
    filter: MatchFilter,
    candidate_test: Option<Box<CandidateTest<'a>>>,
    exec_test: Option<Box<units::ExecTest<'a>>>,
}

impl<'a> RegExpCursor<'a> {
    pub fn new(text: &'a Text, pattern: &str) -> Result<Self, SearchError> {
        Self::in_range(text, pattern, 0..text.len(), CursorOptions::default())
    }

    pub fn in_range(
        text: &'a Text,
        pattern: &str,
        range: Range<usize>,
        options: CursorOptions,
    ) -> Result<Self, SearchError> {
        check_range(text, &range)?;
        let lines = SearchLines::for_scan(text, &range, None);
        Ok(Self::with_pattern(
            text,
            range,
            RegExpPattern::new(pattern, options.ignore_case)?,
            MatchFilter::new(options.whole_word),
            lines,
            [false; 2],
            None,
        ))
    }

    /// Search a range with a candidate test, as in [`Self::with_candidate_test`].
    ///
    /// # Errors
    ///
    /// Return [`SearchError::InvalidRange`] or [`SearchError::InvalidRegExp`]
    /// before calling the test if the range or pattern is invalid.
    pub fn in_range_with_test(
        text: &'a Text,
        pattern: &str,
        range: Range<usize>,
        options: CursorOptions,
        test: impl FnMut(&SearchMatch<'a>, &'a str, usize) -> bool + Send + Sync + 'a,
    ) -> Result<Self, SearchError> {
        Ok(Self::in_range(text, pattern, range, options)?.with_candidate_test(test))
    }

    /// Test each eligible match before returning it. The callback receives the
    /// match with captures, the original text of the current regex input
    /// window, and the window's start in UTF-8 bytes. A linewise window starts
    /// at the line start, even when the scan starts partway through a line.
    /// A multiline window starts at the range start and can grow as needed.
    ///
    /// The test runs after whole-word checks and empty-match suppression.
    /// Rejecting a candidate resumes the scan after that candidate; it does
    /// not retry at an overlapping start or a different alternative.
    pub fn with_candidate_test(
        mut self,
        test: impl FnMut(&SearchMatch<'a>, &'a str, usize) -> bool + Send + Sync + 'a,
    ) -> Self {
        self.candidate_test = Some(Box::new(test));
        self
    }

    /// Test a representable byte range with the lossless exec data from the VM window.
    /// `index` is window-relative in UTF-16 units, not a document byte offset.
    pub fn with_exec_test(
        mut self,
        test: impl FnMut(Range<usize>, RegExpExec<'_>) -> bool + Send + Sync + 'a,
    ) -> Self {
        self.exec_test = Some(Box::new(test));
        self
    }

    pub(super) fn with_pattern(
        text: &'a Text,
        range: Range<usize>,
        pattern: RegExpPattern,
        filter: MatchFilter,
        lines: SearchLines,
        [split_left, split_right]: [bool; 2],
        width_source: Option<Text>,
    ) -> Self {
        let source = text.as_str();
        let from = range.start;
        let mut cursor = Self {
            text,
            source,
            pattern,
            limit: range.end,
            input: range,
            lines,
            width_source,
            projected: None,
            units: Box::default(),
            window: Window::default(),
            split_left,
            split_right,
            next_line: None,
            position: Some(from + 4 * usize::from(split_left)),
            last_end: None,
            filter,
            candidate_test: None,
            exec_test: None,
        };
        if cursor.pattern.multiline {
            cursor.set_chunk(FIRST_CHUNK_UNITS);
        } else if matches!(lines, SearchLines::Stored) {
            let line = text.line_at(from).expect("valid scan start");
            cursor.set_line(line.range.start);
        } else {
            let before = &source[..from];
            let last_break = if lines.breaks_lone_cr() {
                before.rfind(LOGICAL_BREAKS)
            } else {
                before.rfind('\n')
            };
            let start = last_break.map_or(0, |at| at + 1);
            cursor.set_line(start);
        }
        cursor
    }

    fn set_input(&mut self, range: Range<usize>) {
        self.input = range;
        // Only multiline windows include line breaks. A linewise window
        // always borrows the original bytes without its terminator.
        self.projected = (self.lines.normalizes_crlf() && self.pattern.multiline)
            .then(|| self.lines.project(self.text, self.input.clone()))
            .filter(|input| matches!(input.text, Cow::Owned(_)));
        self.window = Window::default();
        *self.units = window::Input::new(
            self.input_text(),
            self.split_left,
            self.split_right && self.input.end == self.limit,
            self.filter.has_whole_word(),
        );
        if self.pattern.multiline || self.pattern.matcher.needs_width() {
            self.units.wide = self
                .width_source
                .as_ref()
                .unwrap_or(self.text)
                .search_subject_is_wide(
                    self.input.clone(),
                    self.units.units.len(),
                    self.units.wide,
                    self.pattern.multiline,
                );
        }
    }
    fn input_text(&self) -> &str {
        self.projected.as_ref().map_or_else(
            || &self.source[self.input.clone()],
            |input| input.text.as_ref(),
        )
    }

    fn find_break(&self, source: &str) -> Option<usize> {
        if self.lines.breaks_lone_cr() {
            source.find(LOGICAL_BREAKS)
        } else {
            source.find('\n')
        }
    }

    fn set_line(&mut self, start: usize) {
        if matches!(self.lines, SearchLines::Stored) {
            let line = self.text.line_at(start).expect("valid line start");
            let end = line.range.end.min(self.limit);
            self.next_line = if end < self.limit {
                self.text.line(line.number + 1).map(|next| next.range.start)
            } else {
                None
            };
            self.set_input(start..end);
            return;
        }
        let end = self
            .find_break(&self.source[start..self.limit])
            .map_or(self.limit, |offset| start + offset);
        self.next_line = (end < self.limit).then(|| {
            let crlf = self.lines.breaks_lone_cr() && self.source[end..].starts_with("\r\n");
            end + 1 + usize::from(crlf)
        });
        self.set_input(start..self.line_end(start, end));
    }

    fn set_chunk(&mut self, units: usize) {
        let start = self.input.start;
        // When the nominal cut precedes the limit, upstream reads to the
        // line end even if this overshoots the requested range.
        let (bytes, extra) = take_units(
            self.text,
            start..self.limit,
            units.saturating_add(usize::from(self.split_left)),
            self.lines,
            false,
        );
        let cut = start + bytes;
        let end = if cut == self.limit && (extra == 0 || self.split_right) {
            self.limit
        } else if matches!(self.lines, SearchLines::Stored) {
            self.text.line_at(cut).expect("valid chunk cut").range.end
        } else {
            self.find_break(&self.source[cut..])
                .map_or(self.source.len(), |offset| {
                    self.line_end(start, cut + offset)
                })
        };
        self.set_input(start..end);
    }

    fn line_end(&self, start: usize, end: usize) -> usize {
        let strip_cr = !self.lines.breaks_lone_cr()
            && self.source.as_bytes().get(end) == Some(&b'\n')
            && self.source[start..end].ends_with('\r');
        end - usize::from(strip_cr)
    }

    fn advance_input(&mut self) {
        if self.pattern.multiline && self.input.end != self.limit {
            let units = self.units.units.len();
            self.set_chunk(units.saturating_mul(2));
        } else {
            self.position = self.next_line;
            if let Some(start) = self.next_line {
                self.set_line(start);
            }
        }
    }

    fn original_range(&self, range: Range<usize>) -> Range<usize> {
        match &self.projected {
            Some(input) => input.original_byte(range.start)..input.original_byte(range.end),
            None => range,
        }
    }
}

impl<'a> RegExpCursor<'a> {
    fn candidate(
        &self,
        range: Range<usize>,
        slots: &[Option<Range<usize>>],
    ) -> Option<SearchMatch<'a>> {
        let input = self.input_text();
        let raw = &self.source[self.input.clone()];
        let full = input.get(range.clone())?;
        let original = self.original_range(range.clone());
        let from = self.input.start + original.start;
        let to = self.input.start + original.end;
        if full.is_empty() {
            if !self.pattern.multiline && self.last_end == Some(from) {
                return None;
            }
        } else {
            let (window, local, edges) = self.units.word_window(input, range);
            if !self.filter.matches_regexp_word(window, local, edges) {
                return None;
            }
        }
        let text = &raw[original];
        let mut captures = Vec::with_capacity(slots.len() + 1);
        captures.push(Some(text));
        for slot in slots {
            captures.push(if let Some(span) = slot {
                let span = self.units.range(span.clone());
                input.get(span.clone())?;
                Some(&raw[self.original_range(span)])
            } else {
                None
            });
        }
        Some(SearchMatch {
            range: from..to,
            precise: true,
            text,
            captures,
        })
    }

    /// Return the next representable match. An execution error ends the scan.
    pub fn try_next(&mut self) -> Result<Option<SearchMatch<'a>>, RegExpError> {
        while let Some(position) = self.position {
            let offset = position - self.input.start;
            let byte = self
                .projected
                .as_ref()
                .map_or(offset, |p| p.normalized_byte(offset));
            let Some(at) = self.units.offset(byte) else {
                self.advance_input();
                continue;
            };
            let hit = self
                .pattern
                .matcher
                .exec(
                    &self.units.units,
                    at,
                    &mut self.window,
                    self.units.wide,
                    self.pattern.multiline,
                )
                .inspect_err(|_| self.position = None)?;
            let Some(hit) = hit else {
                self.advance_input();
                continue;
            };
            if self.pattern.multiline
                && self.input.end < self.limit
                && self.units.units.len() - hit.range.end < CHUNK_END_MARGIN_UNITS
            {
                self.advance_input();
                continue;
            }
            let range = self.units.range(hit.range.clone());
            let input = self.input_text();
            let resume = input.ceil_char_boundary(range.end);
            let resume = self.input.start + self.original_range(resume..resume).end;
            let raw = &self.source[self.input.clone()];
            let start = self.input.start;
            let at_line_end = range.start == input.len() && !self.pattern.multiline;
            let empty = range.is_empty() && input.is_char_boundary(range.end);
            let found = self.candidate(range, &hit.captures).filter(|found| {
                self.filter.accepts(found)
                    && self
                        .candidate_test
                        .as_mut()
                        .is_none_or(|test| test(found, raw, start))
                    && self.exec_test.as_mut().is_none_or(|test| {
                        test(
                            found.range.clone(),
                            self.pattern.matcher.exec_data(&self.units.units, &hit),
                        )
                    })
            });
            if at_line_end {
                self.advance_input();
            } else if empty {
                let rest = &self.source[resume..];
                self.position =
                    if rest.starts_with("\r\n") && self.lines.projects_pair(self.text, resume) {
                        Some(resume + 2)
                    } else {
                        rest.chars().next().map(|ch| resume + ch.len_utf8())
                    };
            } else {
                self.position = Some(resume);
            }
            if let Some(found) = found {
                self.last_end = Some(found.range.end);
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}
impl<'a> Iterator for RegExpCursor<'a> {
    type Item = SearchMatch<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        self.try_next().ok().flatten()
    }
}
impl FusedIterator for RegExpCursor<'_> {}
