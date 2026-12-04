mod bounded;
mod folded_input;
mod split_input;
mod translate;

pub(super) use bounded::{MAX_PATTERN_BYTES, compile_utf16};
pub(super) use translate::{CaptureNames, ScopedModifiers, capture_name, scoped_modifiers};

use std::{borrow::Cow, iter::FusedIterator, ops::Range, sync::Arc};

use regex::{Captures, Regex, RegexBuilder};

use super::{
    CursorOptions, SearchError, SearchLines, SearchMatch, check_range, filter::MatchFilter,
    take_units,
};
use crate::{Text, line_projection::NormalizedInput};
use folded_input::FoldedInput;
use split_input::{SplitInput, SplitSide};
use translate::translate;

const FIRST_CHUNK_UNITS: usize = 5000;
const CHUNK_END_MARGIN_UNITS: usize = 10;
const LOGICAL_BREAKS: [char; 2] = ['\r', '\n'];

#[derive(Clone, Debug)]
pub(super) struct RegExpPattern {
    matcher: Matcher,
    multiline: bool,
    fold_word_boundary: bool,
}

impl RegExpPattern {
    pub(super) fn new(pattern: &str, ignore_case: bool) -> Result<Self, SearchError> {
        // CodeMirror tests the raw source, not whether a parsed atom can match
        // a line terminator. For example, `\n` switches modes but `\x0A` does not.
        let multiline = pattern.contains(['\n', '\r'])
            || pattern.as_bytes().windows(2).any(|pair| {
                matches!(
                    pair,
                    [b'\\', b's' | b'W' | b'D' | b'n' | b'r'] | [b'[', b'^']
                )
            });
        let (matcher, fold_word_boundary) = match translate(pattern, ignore_case) {
            Ok(translated) => {
                let regex = RegexBuilder::new(&translated.source)
                    .multi_line(true)
                    .crlf(true)
                    .case_insensitive(ignore_case)
                    .build()
                    .map_err(|err| SearchError::InvalidRegExp(err.to_string()))?;
                // Groups with bounded repetitions can need capture resets or
                // must skip empty iterations. Keep the linear matcher when
                // the pattern exceeds the static limits.
                let checked = if translated.line_anchor
                    || (pattern.contains('(') && pattern.contains(['?', '{']))
                {
                    bounded::compile(
                        pattern,
                        ignore_case,
                        bounded::Purpose::Linear {
                            line_anchor: translated.line_anchor,
                        },
                    )
                    .ok()
                } else {
                    None
                };
                match checked {
                    Some(checked) if !checked.anchors_only => {
                        (Matcher::Bounded(checked.regex), false)
                    }
                    anchors => (
                        Matcher::Linear {
                            regex,
                            capture_slots: translated.capture_slots,
                            ecmascript_anchors: anchors.map(|checked| Arc::new(checked.regex)),
                        },
                        ignore_case && translated.word_boundary,
                    ),
                }
            }
            Err(err) => match bounded::compile(pattern, ignore_case, bounded::Purpose::Fallback) {
                Ok(checked) => (Matcher::Bounded(checked.regex), false),
                Err(_) => return Err(err),
            },
        };
        Ok(Self {
            matcher,
            multiline,
            fold_word_boundary,
        })
    }

    pub(super) fn is_multiline(&self) -> bool {
        self.multiline
    }
}

#[derive(Clone, Debug)]
enum Matcher {
    Linear {
        regex: Regex,
        capture_slots: usize,
        ecmascript_anchors: Option<Arc<regress::Regex>>,
    },
    Bounded(regress::Regex),
}

impl Matcher {
    fn split_edge_matcher(&self, pattern: &str, ignore_case: bool) -> Option<Arc<regress::Regex>> {
        match self {
            Self::Bounded(regex) => Some(Arc::new(regex.clone())),
            Self::Linear {
                ecmascript_anchors: Some(regex),
                ..
            } => Some(Arc::clone(regex)),
            Self::Linear { .. } => {
                // The UTF-16 backend requires the same work bound as lookaround.
                bounded::compile(pattern, ignore_case, bounded::Purpose::SplitEdge)
                    .ok()
                    .map(|checked| Arc::new(checked.regex))
            }
        }
    }

    fn needs_ecmascript_anchors(&self, input: &str) -> bool {
        matches!(
            self,
            Self::Linear {
                ecmascript_anchors: Some(_),
                ..
            }
        ) && (input.contains(['\u{2028}', '\u{2029}']) || input.contains("\r\n"))
    }

    fn captures_at<'a>(
        &self,
        input: &'a str,
        offset: usize,
        use_ecmascript_anchors: bool,
    ) -> Option<MatchRanges<'a>> {
        let bounded = match self {
            Self::Linear {
                ecmascript_anchors: Some(bounded),
                ..
            } if use_ecmascript_anchors => bounded,
            Self::Linear {
                regex,
                capture_slots,
                ..
            } => {
                let captures = regex.captures_at(input, offset)?;
                return Some(MatchRanges::Linear {
                    captures,
                    slots: *capture_slots,
                });
            }
            Self::Bounded(bounded) => bounded,
        };
        bounded
            .find_from(input, offset)
            .next()
            .map(MatchRanges::Bounded)
    }
}

enum MatchRanges<'a> {
    Linear {
        captures: Captures<'a>,
        slots: usize,
    },
    Bounded(regress::Match),
    Split(regress::Match, &'a SplitInput, &'a str),
}

impl MatchRanges<'_> {
    fn range(&self, group: usize) -> Option<Range<usize>> {
        match self {
            Self::Linear { captures, .. } => captures.get(group).map(|matched| matched.range()),
            Self::Bounded(matched) => matched.group(group),
            Self::Split(matched, input, text) => input.byte_range(text, matched.group(group)?),
        }
    }

    fn captures_have_byte_ranges(&self) -> bool {
        match self {
            Self::Split(matched, input, text) => matched
                .captures
                .iter()
                .flatten()
                .all(|range| input.byte_range(text, range.clone()).is_some()),
            _ => true,
        }
    }

    fn len(&self) -> usize {
        match self {
            // Optimization can drop trailing captures in branches that never match.
            Self::Linear { slots, .. } => *slots,
            Self::Bounded(matched) | Self::Split(matched, ..) => matched.captures.len() + 1,
        }
    }
}

type CandidateTest<'a> = dyn FnMut(&SearchMatch<'a>, &'a str, usize) -> bool + Send + Sync + 'a;

/// Iterate over non-overlapping ECMAScript matches and captures in UTF-8 bytes.
/// Use [`Self::with_candidate_test`] to accept or reject individual candidates.
/// Lookaround, backreferences, and word boundaries in mixed case scopes
/// require a small static work bound. Unicode property escapes, including
/// complements and bracket classes, count toward the same work bound.
/// Inside a capture, numbered and named
/// backreferences can refer only to groups whose closing parentheses precede
/// the reference. For a duplicate name, all of its slots must already be closed.
/// Counted groups that contain captures use the same bound to clear stale
/// captures between repetitions. Bounded repeats also skip empty iterations
/// after reaching their minimum, as in ECMAScript. Captures skipped by zero
/// repetitions or unreachable branches keep their numbered slots even in the
/// linear matcher. An unset capture is distinct from one that matches empty text.
/// Other patterns use the linear matcher, except that statically bounded
/// line anchors use the ECMAScript matcher in windows containing U+2028,
/// U+2029, or a raw CRLF. This does not change the windows or bytes.
///
/// Whole-word mode uses the pinned cluster boundaries in the current regex
/// input window. It does not inspect text outside that window. Empty matches
/// bypass the word check.
///
/// Captures with ECMAScript names occupy separate numbered slots. The same
/// name can appear in disjoint alternatives, but not twice on one branch.
/// A named backreference to duplicate names uses the active slot. Both the
/// original pattern and the expanded references must fit the static limits.
/// This does not support lone surrogate escapes or all ECMAScript group syntax.
/// In linear patterns, `\p{Surrogate}` matches nothing and `\P{Surrogate}`
/// matches every Unicode scalar in the current input window.
/// With the linear matcher, anchors treat CRLF as one break and do not
/// recognize U+2028 or U+2029. Matches and capture values in repeated groups
/// can differ when the pattern exceeds the static work bound. Case-insensitive
/// `\P` in linear patterns folds the complement, also within explicit `i`
/// scopes and bracket classes. Unicode property and case-folding tables still
/// depend on the native regex backend.
pub struct RegExpCursor<'a> {
    text: &'a Text,
    source: &'a str,
    pattern: RegExpPattern,
    limit: usize,
    input: Range<usize>,
    lines: SearchLines,
    projected: Option<NormalizedInput<'a>>,
    use_ecmascript_anchors: bool,
    folded: Option<Box<FoldedInput>>,
    split_edge: Option<Box<SplitEdge>>,
    next_line: Option<usize>,
    position: Option<usize>,
    last_end: Option<usize>,
    filter: MatchFilter,
    candidate_test: Option<Box<CandidateTest<'a>>>,
}

struct SplitEdge {
    side: SplitSide,
    matcher: Arc<regress::Regex>,
    input: Option<SplitInput>,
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
        Ok(Self::with_pattern(
            text,
            range,
            RegExpPattern::new(pattern, options.ignore_case)?,
            MatchFilter::new(options.whole_word),
            SearchLines::Raw,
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

    pub(super) fn with_pattern(
        text: &'a Text,
        range: Range<usize>,
        pattern: RegExpPattern,
        filter: MatchFilter,
        lines: SearchLines,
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
            projected: None,
            use_ecmascript_anchors: false,
            folded: None,
            split_edge: None,
            next_line: None,
            position: Some(from),
            last_end: None,
            filter,
            candidate_test: None,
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

    /// The highlight margin ends inside the last scalar of this byte range.
    pub(super) fn limit_to_high_surrogate(&mut self, pattern: &str, ignore_case: bool) {
        debug_assert!(!self.pattern.multiline);
        if self.prepare_split_edge(pattern, ignore_case, SplitSide::Right) {
            self.set_split_input();
        }
    }

    /// Keep the low surrogate in a multiline window, but scan after it.
    pub(super) fn start_at_low_surrogate(&mut self, pattern: &str, ignore_case: bool) -> bool {
        debug_assert!(self.pattern.multiline);
        if !self.prepare_split_edge(pattern, ignore_case, SplitSide::Left) {
            return false;
        }
        self.position = Some(self.input.start + 4);
        self.set_chunk(FIRST_CHUNK_UNITS);
        true
    }

    fn prepare_split_edge(&mut self, pattern: &str, ignore_case: bool, side: SplitSide) -> bool {
        self.split_edge = self
            .pattern
            .matcher
            .split_edge_matcher(pattern, ignore_case)
            .map(|matcher| {
                Box::new(SplitEdge {
                    side,
                    matcher,
                    input: None,
                })
            });
        self.split_edge.is_some()
    }

    fn set_split_input(&mut self) -> bool {
        let Some(edge) = self.split_edge.as_ref() else {
            return false;
        };
        if edge.side == SplitSide::Right && self.input.end != self.limit {
            return false;
        }
        let split = SplitInput::new(self.input_text(), self.filter.has_whole_word(), edge.side);
        self.split_edge.as_mut().unwrap().input = Some(split);
        self.folded = None;
        true
    }

    fn left_split_units(&self) -> usize {
        usize::from(
            self.split_edge
                .as_ref()
                .is_some_and(|edge| edge.side == SplitSide::Left),
        )
    }

    fn set_input(&mut self, range: Range<usize>) {
        self.input = range;
        // Only multiline windows include line breaks. A linewise window
        // always borrows the original bytes without its terminator.
        self.projected = (self.lines.normalizes_crlf() && self.pattern.multiline)
            .then(|| self.lines.project(self.text, self.input.clone()))
            .filter(|input| matches!(input.text, Cow::Owned(_)));
        if self.set_split_input() {
            return;
        }
        let input = self.input_text();
        let use_ecmascript_anchors = self.pattern.matcher.needs_ecmascript_anchors(input);
        self.folded = if self.pattern.fold_word_boundary && !use_ecmascript_anchors {
            FoldedInput::new(input)
        } else {
            None
        };
        self.use_ecmascript_anchors = use_ecmascript_anchors;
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
        // Use the line end at the UTF-16 cut, or the range end if it comes first.
        let (bytes, _) = take_units(
            self.text,
            start..self.limit,
            units.saturating_add(self.left_split_units()),
            self.lines,
            false,
        );
        let cut = start + bytes;
        let end = if cut == self.limit {
            self.limit
        } else if matches!(self.lines, SearchLines::Stored) {
            self.text
                .line_at(cut)
                .expect("valid chunk cut")
                .range
                .end
                .min(self.limit)
        } else {
            self.find_break(&self.source[cut..self.limit])
                .map_or(self.limit, |offset| self.line_end(start, cut + offset))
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
        if self.pattern.multiline && self.input.end < self.limit {
            let units = self.input_text().encode_utf16().count() - self.left_split_units();
            self.set_chunk(units.saturating_mul(2));
        } else {
            self.position = self.next_line;
            if let Some(start) = self.next_line {
                self.set_line(start);
            }
        }
    }

    fn captures<'i>(&'i self, source: &'i str, offset: usize) -> Option<MatchRanges<'i>> {
        if let Some(edge) = &self.split_edge
            && let Some(input) = &edge.input
        {
            let mut matched = input.captures_at(&edge.matcher, offset)?;
            if self.pattern.multiline
                && matched.range.is_empty()
                && input.byte_range(source, matched.range.clone()) == Some(offset..offset)
            {
                matched = input.captures_at(&edge.matcher, retry_empty_at(source, offset)?)?;
            }
            return Some(MatchRanges::Split(matched, input, source));
        }
        if offset > source.len() {
            return None;
        }
        let (input, at) = self.folded.as_ref().map_or((source, offset), |folded| {
            (folded.text.as_str(), folded.folded_offset(offset))
        });
        let captures_at = |at| {
            self.pattern
                .matcher
                .captures_at(input, at, self.use_ecmascript_anchors)
        };
        let captures = captures_at(at)?;
        if self.pattern.multiline && captures.range(0) == Some(at..at) {
            // The second attempt moves by one UTF-16 unit. In ECMAScript u
            // mode a position inside a pair resolves to the start of that pair.
            captures_at(retry_empty_at(input, at)?)
        } else {
            Some(captures)
        }
    }

    fn unfolded_range(&self, range: Range<usize>) -> Range<usize> {
        match &self.folded {
            Some(folded) => folded.source_range(range),
            None => range,
        }
    }

    fn original_range(&self, range: Range<usize>) -> Range<usize> {
        match &self.projected {
            Some(input) => input.original_byte(range.start)..input.original_byte(range.end),
            None => range,
        }
    }
}

fn retry_empty_at(input: &str, at: usize) -> Option<usize> {
    let ch = input[at..].chars().next()?;
    Some(
        at + if ch.len_utf16() == 2 {
            0
        } else {
            ch.len_utf8()
        },
    )
}

impl<'a> Iterator for RegExpCursor<'a> {
    type Item = SearchMatch<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some(position) = self.position {
            let input = self.input_text();
            let offset = position - self.input.start;
            let offset = self
                .projected
                .as_ref()
                .map_or(offset, |input| input.normalized_byte(offset));
            let Some(captures) = self.captures(input, offset) else {
                self.advance_input();
                continue;
            };
            let Some(entire) = captures.range(0) else {
                // The only match endpoint without a byte offset is at the
                // end of the clipped line. No further match can be returned.
                self.advance_input();
                continue;
            };
            let range = self.unfolded_range(entire);
            if self.pattern.multiline
                && self.input.end < self.limit
                && input[range.end..]
                    .encode_utf16()
                    .take(CHUNK_END_MARGIN_UNITS)
                    .count()
                    < CHUNK_END_MARGIN_UNITS
            {
                // A larger window may let the match extend or choose another branch.
                self.advance_input();
                continue;
            }
            let raw = &self.source[self.input.clone()];
            let input_start = self.input.start;
            let original = self.original_range(range.clone());
            let from = input_start + original.start;
            let to = input_start + original.end;
            let eligible = if from == to {
                self.pattern.multiline || self.last_end != Some(from)
            } else if let MatchRanges::Split(_, edge, _) = &captures
                && let Some((window, local, units)) = edge.word_window(range.clone())
            {
                self.filter.matches_regexp_word(window, local, units)
            } else {
                self.filter
                    .matches_regexp_word(input, range.clone(), [None; 2])
            };
            let found = (eligible && captures.captures_have_byte_ranges()).then(|| SearchMatch {
                range: from..to,
                precise: true,
                text: &raw[original],
                captures: (0..captures.len())
                    .map(|group| {
                        captures
                            .range(group)
                            .map(|range| &raw[self.original_range(self.unfolded_range(range))])
                    })
                    .collect(),
            });
            if from == self.input.end && !self.pattern.multiline {
                self.advance_input();
            } else if from == to {
                let rest = &self.source[to..];
                self.position =
                    if rest.starts_with("\r\n") && self.lines.projects_pair(self.text, to) {
                        Some(to + 2)
                    } else {
                        rest.chars().next().map(|ch| to + ch.len_utf8())
                    };
            } else {
                self.position = Some(to);
            }
            if let Some(found) = found
                && self.filter.accepts(&found)
                && self
                    .candidate_test
                    .as_mut()
                    .is_none_or(|test| test(&found, raw, input_start))
            {
                self.last_end = Some(to);
                return Some(found);
            }
        }
        None
    }
}

impl FusedIterator for RegExpCursor<'_> {}

#[cfg(test)]
mod tests {
    use super::{Matcher, RegExpPattern};

    #[test]
    fn capture_names_do_not_change_matcher_limits() {
        let linear = RegExpPattern::new(r"(?<$term>a+)", false).unwrap().matcher;
        assert!(matches!(linear, Matcher::Linear { .. }));
        let bounded = RegExpPattern::new(r"(?<\u0024>a)\k<$>", false)
            .unwrap()
            .matcher;
        assert!(matches!(bounded, Matcher::Bounded(_)));
        for pattern in [
            r"(?<$term>a+)\k<$term>",
            r"(?<a\u003Ea+>)\k<a>", // The escaped delimiter precedes the unbounded body.
        ] {
            assert!(RegExpPattern::new(pattern, false).is_err(), "{pattern}");
        }
    }

    #[test]
    fn counted_captures_use_the_same_static_work_limits() {
        let matcher = RegExpPattern::new(r"(?:([ab])|c){2}", false)
            .unwrap()
            .matcher;
        assert!(matches!(matcher, Matcher::Bounded(_)));
        for pattern in [
            r"(?:([ab])|c)+",        // Unbounded repetition.
            r"(?:([ab])|c){1,}",     // Open upper limit.
            r"(?:([ab])|c){17}",     // Repeat count.
            r"(?:([ab])|c){16}",     // Path count.
            r"(?:([a-z]{1,5})){2}",  // Capture work.
            r"(?:([ab])|c){1}",      // No capture to clear from an earlier iteration.
            r"a(?:b|c){0}",          // No capture slot to preserve.
            r"a(?:([ab])|c){0}",     // Linear matching retains skipped slots.
            r"a(b){0}c+",            // Unbounded sibling.
            r"a(b){0}c{17}",         // Repeat limit of sibling.
            r"a(?:([a-z]{1,5})){0}", // Capture work.
        ] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(matches!(matcher, Matcher::Linear { .. }), "{pattern}");
        }
    }

    #[test]
    fn empty_iterations_use_the_same_static_work_limits() {
        for pattern in [r"(a?)?b", r"(?:|é)?b", r"((a)?){0,1}b", r"(^)?a"] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(matches!(matcher, Matcher::Bounded(_)), "{pattern}");
        }
        for pattern in [
            r"(a)?b",            // The optional atom cannot match empty text.
            r"(?:a?){1}b",       // The iteration is required.
            r"(a?)?b+",          // Unbounded sibling.
            r"(a?)?b{17}",       // Repeat count.
            r"(a?)?b(?:c?){16}", // Path count.
            r"(a?)?([a-z]{16})", // Capture work.
        ] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(matches!(matcher, Matcher::Linear { .. }), "{pattern}");
        }
        assert!(RegExpPattern::new(r"(?=a+)(a?)?b", false).is_err());
    }

    #[test]
    fn split_edge_matcher_uses_the_same_static_work_limits() {
        for pattern in [r"(é😀)|(é)", r"(é)(?=\uD83D)", r"(é)$|(é)"] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(matcher.split_edge_matcher(pattern, false).is_some());
        }
        for pattern in [
            r"(é)+",
            r"é{17}",
            r"(é?){16}",
            r"([a-z]{1,5})",
            r"\p{Letter}{16}\P{Letter}{16}",
        ] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(matches!(matcher, Matcher::Linear { .. }), "{pattern}");
            assert!(
                matcher.split_edge_matcher(pattern, false).is_none(),
                "{pattern}"
            );
        }
    }

    #[test]
    fn ecmascript_anchors_use_the_same_static_work_limits() {
        let matcher = RegExpPattern::new(r"^(a{1,3})$", false).unwrap().matcher;
        for input in ["a\u{2028}a", "a\u{2029}a", "a\r\na"] {
            assert!(matcher.needs_ecmascript_anchors(input));
        }
        for input in ["a\na", "a\ra"] {
            assert!(!matcher.needs_ecmascript_anchors(input));
        }
        for pattern in [
            r"^(a+)$",         // Unbounded repetition.
            r"^a{17}$",        // Repeat count.
            r"^(a?){16}$",     // Path count.
            r"^([a-z]{1,5})$", // Capture work.
            r"(?-m:^(a)$)",    // No active multiline anchors.
            r"\^a[$]",         // Literal anchor characters.
        ] {
            let matcher = RegExpPattern::new(pattern, false).unwrap().matcher;
            assert!(
                matches!(
                    matcher,
                    Matcher::Linear {
                        ecmascript_anchors: None,
                        ..
                    }
                ),
                "{pattern}"
            );
        }
    }
}
