use std::{fmt, iter::FusedIterator, ops::Range};

use codemirror_state::utf16::Text;

use crate::SearchError;

pub(in crate::search) use pattern::{UnitRegex, compile, uses_multiline_window};
pub(in crate::search) use thompson::Window;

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

/// Exec-array data for a direct regex candidate. All offsets and text here
/// use UTF-16, including when the outer cursor reports a byte range.
#[derive(Debug)]
pub struct RegExpExec<'a> {
    pub index: usize,
    pub input: &'a [u16],
    pub captures: Vec<Option<&'a [u16]>>,
    /// Absent without named groups. An unmatched group has a key but no value.
    pub groups: Option<RegExpGroups<'a>>,
}

/// Named captures in declaration order, including nonparticipating groups.
#[derive(Debug)]
pub struct RegExpGroups<'a>(pub(super) Vec<(&'a str, Option<&'a [u16]>)>);

impl<'a> RegExpGroups<'a> {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&'a str, Option<&'a [u16]>)> + '_ {
        self.0.iter().copied()
    }

    pub fn get(&self, name: &str) -> Option<&Option<&'a [u16]>> {
        self.0
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }
}

impl<'a> std::ops::Index<&str> for RegExpGroups<'a> {
    type Output = Option<&'a [u16]>;
    fn index(&self, name: &str) -> &Self::Output {
        self.get(name).expect("no such named group")
    }
}

pub(in crate::search) type ExecTest<'a> =
    dyn FnMut(Range<usize>, RegExpExec<'_>) -> bool + Send + Sync + 'a;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegExpError {
    InvalidRange,
    Pattern(SearchError),
    ResourceLimit,
    Engine(String),
}

impl fmt::Display for RegExpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRange => f.write_str("search range is not a valid UTF-16 unit range"),
            Self::Pattern(error) => error.fmt(f),
            Self::ResourceLimit => f.write_str("regular expression resource limit exceeded"),
            Self::Engine(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RegExpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pattern(error) => Some(error),
            _ => None,
        }
    }
}

/// Iterate over exact, non-overlapping unit matches using a subset of
/// ECMAScript regex syntax. Search always uses Unicode and multiline anchor
/// flags (`mu`, or `miu` for ignore-case). Pass a raw pattern, without slash
/// delimiters or flags. Compilers can reject valid patterns based on static
/// work limits.
///
/// The ordered Thompson tier handles `*`, `+`, and `{n,}` without a VM work
/// limit when the pattern does not need to copy captured text. It accepts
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
/// as `RGI_Emoji` are invalid. Positive and negative lookaround use an ordered
/// pass per assertion over the current window. Results and positive captures
/// are cached by position until the window changes. For a fixed pattern,
/// these tables use space proportional to the window length. Lookbehind reads backward.
/// Patterns outside the bounded and Thompson tiers use the native UTF-16
/// RegExp VM. This includes general references that copy captured text. The
/// VM limits work and scratch. Use [`Self::try_next`] to distinguish an
/// execution error from the end of the scan. The Iterator stops on either.
/// On VM exhaustion, a bounded ASCII replay can compare captured spans exactly;
/// a regular superset can prove a miss but cannot supply a match. If neither
/// settles the scan, `try_next` returns the error. Oversized patterns with a
/// verified syntax but no executable program also return a limit on execution.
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
/// For folded backreferences, the VM also uses the pinned V8 subject width.
/// Editing a line can retain a wide backing without retaining the removed
/// units. Multiline cursors on the same logical document share the width of
/// their cached window; independent documents with equal units do not. Width
/// can change a comparison, but cannot expose text outside the input window.
///
/// A right cut can expose an unpaired high surrogate. Scan starts and
/// post-match positions skip runs of low surrogates, even lone ones, as in
/// Search 6.7.3. This does not change the input seen by assertions or round
/// the ranges of matches. Use [`Self::with_exec_test`] to filter candidates.
pub struct RegExpCursor<'a> {
    text: &'a Text,
    regex: pattern::UnitRegex,
    multiline: bool,
    limit: usize,
    origin: usize,
    position: usize,
    last_end: Option<usize>,
    input: Vec<u16>,
    window: thompson::Window,
    wide: bool,
    done: bool,
    test: Option<Box<ExecTest<'a>>>,
}

impl<'a> RegExpCursor<'a> {
    /// Search the whole document, case-sensitively.
    ///
    /// # Errors
    ///
    /// Return a compilation error for invalid or unsupported patterns, or
    /// [`RegExpError::ResourceLimit`] if VM compilation exceeds its budget.
    pub fn new(text: &'a Text, pattern: &[u16]) -> Result<Self, RegExpError> {
        Self::in_range(text, pattern, 0..text.len(), false)
    }

    /// Search a unit range. Either endpoint can lie inside a surrogate pair.
    ///
    /// # Errors
    ///
    /// Return [`RegExpError::InvalidRange`] for a reversed or out-of-bounds
    /// range. Otherwise compilation errors are the same as for [`Self::new`].
    pub fn in_range(
        text: &'a Text,
        pattern: &[u16],
        range: Range<usize>,
        ignore_case: bool,
    ) -> Result<Self, RegExpError> {
        if range.start > range.end || range.end > text.len() {
            return Err(RegExpError::InvalidRange);
        }
        let mut cursor = Self::compiled(text, pattern, ignore_case)?;
        cursor.restart(range);
        Ok(cursor)
    }

    // Compile a command scanner without requesting a fictitious 0..0 window.
    pub(super) fn compiled(
        text: &'a Text,
        pattern: &[u16],
        ignore_case: bool,
    ) -> Result<Self, RegExpError> {
        let regex = pattern::compile(pattern, ignore_case)?;
        Ok(Self {
            text,
            regex,
            multiline: pattern::uses_multiline_window(pattern),
            limit: 0,
            origin: 0,
            position: 0,
            last_end: None,
            input: Vec::new(),
            window: thompson::Window::default(),
            wide: false,
            done: true,
            test: None,
        })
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
        self.window = thompson::Window::default();
        self.input.clear();
        let range = range.start..range.end.min(self.limit);
        if self.regex.needs_width() {
            self.wide = self
                .text
                .slice_string_is_wide(range.clone())
                .expect("valid line range");
        }
        self.input
            .extend(self.text.iter_units(range).expect("valid line range"));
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
        self.window = thompson::Window::default();
        let cut = self.origin.saturating_add(units);
        let end = if cut < self.limit {
            self.text.line_at(cut).expect("valid chunk cut").range.end
        } else {
            self.limit
        };
        // The nominal cut can be inside the last line before `limit`, in
        // which case the window goes all the way to that line's end. The
        // following growth step then cuts it back to `limit`.
        // Even a width-insensitive regex warms the document for later cursors.
        self.wide = self
            .text
            .flattened_search_is_wide(self.origin..end)
            .expect("valid chunk range");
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

    fn exec(&mut self, offset: usize) -> Result<Option<UnitMatch>, RegExpError> {
        self.regex.exec(
            &self.input,
            offset,
            &mut self.window,
            self.wide,
            self.multiline,
        )
    }

    /// Receive the candidate document range and exec data from its actual window.
    /// Rejecting it resumes after the candidate, without updating the last accepted end.
    pub fn with_exec_test(
        mut self,
        test: impl FnMut(Range<usize>, RegExpExec<'_>) -> bool + Send + Sync + 'a,
    ) -> Self {
        self.test = Some(Box::new(test));
        self
    }

    fn accepts_exec(&mut self, hit: &UnitMatch) -> bool {
        self.test.as_mut().is_none_or(|test| {
            test(
                self.origin + hit.range.start..self.origin + hit.range.end,
                self.regex.exec_data(&self.input, hit),
            )
        })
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
    ) -> Result<Option<RegExpMatch>, RegExpError> {
        let mut offset = self.position.saturating_sub(self.origin);
        while !self.done && self.position <= self.limit {
            if let Some(matched) = self.exec(offset)? {
                let from = self.origin + matched.range.start;
                let eligible =
                    !matched.range.is_empty() || self.last_end.is_none_or(|end| from > end);
                self.resume_after(&matched);
                let at_line_end = matched.range.start == self.input.len();
                let hit = (eligible
                    && accept(&self.input, self.origin, matched.range.clone())
                    && self.accepts_exec(&matched))
                .then(|| self.result(matched));
                if at_line_end && !self.advance_line() {
                    self.done = true;
                }
                if let Some(hit) = hit {
                    self.last_end = Some(hit.range.end);
                    return Ok(Some(hit));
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
        Ok(None)
    }

    fn next_multiline(
        &mut self,
        accept: &mut impl FnMut(&[u16], usize, Range<usize>) -> bool,
    ) -> Result<Option<RegExpMatch>, RegExpError> {
        loop {
            let offset = self.position - self.origin;
            let candidate = self.exec(offset)?;
            let end = self.input_end();
            if let Some(matched) = candidate
                && (end >= self.limit || self.input.len() - matched.range.end >= CHUNK_MARGIN)
            {
                self.resume_after(&matched);
                if accept(&self.input, self.origin, matched.range.clone())
                    && self.accepts_exec(&matched)
                {
                    return Ok(Some(self.result(matched)));
                }
                continue;
            }
            if end == self.limit {
                return Ok(None);
            }
            self.grow_chunk(self.input.len().saturating_mul(2));
        }
    }

    pub(super) fn next_filtered(
        &mut self,
        mut accept: impl FnMut(&[u16], usize, Range<usize>) -> bool,
    ) -> Result<Option<RegExpMatch>, RegExpError> {
        if self.done {
            return Ok(None);
        }
        let hit = if self.multiline {
            self.next_multiline(&mut accept)
        } else {
            self.next_linewise(&mut accept)
        };
        self.done |= !matches!(hit, Ok(Some(_)));
        hit
    }

    /// Return the next match, or the VM error that terminated the scan.
    pub fn try_next(&mut self) -> Result<Option<RegExpMatch>, RegExpError> {
        self.next_filtered(|_, _, _| true)
    }
}

impl Iterator for RegExpCursor<'_> {
    type Item = RegExpMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.try_next().ok().flatten()
    }
}

impl FusedIterator for RegExpCursor<'_> {}

pub(in crate::search) struct UnitMatch {
    pub(in crate::search) range: Range<usize>,
    pub(in crate::search) captures: Vec<Option<Range<usize>>>,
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
