use std::{collections::VecDeque, iter::FusedIterator, ops::Range, str::CharIndices, sync::Arc};

use unicode_normalization::UnicodeNormalization;

use super::{
    CursorOptions, SearchError, SearchLines, SearchMatch, check_range, filter::MatchFilter,
};
use crate::{Text, TextCursor};

#[derive(Clone, Debug)]
pub(super) struct LiteralPattern {
    data: Arc<PatternData>,
    ignore_case: bool,
    pub(super) units: usize,
}

#[derive(Debug)]
struct PatternData {
    query: Vec<char>,
    fallback: Vec<usize>,
}

impl LiteralPattern {
    pub(super) fn new(query: &str, ignore_case: bool) -> Self {
        let units = query.encode_utf16().count();
        let normalized: String = query.nfkd().collect();
        Self::from_normalized(normalized, ignore_case, units)
    }

    fn from_normalized(normalized: String, ignore_case: bool, units: usize) -> Self {
        let query: Vec<_> = lower_if(normalized, ignore_case).chars().collect();
        let fallback = fallback_table(&query);
        Self {
            data: Arc::new(PatternData { query, fallback }),
            ignore_case,
            units,
        }
    }
}

fn lower_if(text: String, ignore_case: bool) -> String {
    if ignore_case {
        text.to_lowercase()
    } else {
        text
    }
}

type CandidateTest<'a> = dyn FnMut(Range<usize>) -> bool + Send + Sync + 'a;
type Normalizer<'a> = dyn FnMut(&str) -> String + Send + Sync + 'a;

/// An iterator over literal matches. Normalize the entire query and each
/// document scalar with NFKD, as in CodeMirror 6.7.3. Matches use whole
/// source scalars even when `precise` is false. Use
/// [`Self::in_range_with_normalizer`] for a custom transform and
/// [`Self::with_candidate_test`] to accept or reject individual candidates.
pub struct SearchCursor<'a> {
    text: &'a Text,
    source: &'a str,
    base: usize,
    chars: CharIndices<'a>,
    pattern: LiteralPattern,
    filter: MatchFilter,
    fragments: Option<Fragments<'a>>,
    normalize: Option<Box<Normalizer<'a>>>,
    candidate_test: Option<Box<CandidateTest<'a>>>,
    lines: SearchLines,
    matched: usize,
    starts: VecDeque<(usize, bool)>,
}

enum FragmentCursor<'a> {
    Native(TextCursor<'a>),
    Raw {
        source: &'a str,
        lone_cr_breaks: bool,
    },
}

struct Fragments<'a> {
    cursor: FragmentCursor<'a>,
    current: Range<usize>,
}

impl Fragments<'_> {
    fn ending_at(&mut self, end: usize) -> Range<usize> {
        // The completing scalar belongs to this fragment even if it ends
        // exactly at the fragment's right edge.
        while self.current.end < end {
            let start = self.current.end;
            let len = match &mut self.cursor {
                FragmentCursor::Native(cursor) => {
                    cursor.next().expect("match within scan range").len()
                }
                FragmentCursor::Raw {
                    source,
                    lone_cr_breaks,
                } => {
                    let remaining = &source[start..];
                    let ending = if *lone_cr_breaks {
                        remaining.find(['\r', '\n'])
                    } else {
                        remaining
                            .find('\n')
                            .map(|lf| lf - usize::from(remaining[..lf].ends_with('\r')))
                    };
                    match ending {
                        Some(0) => 1 + usize::from(remaining.starts_with("\r\n")),
                        Some(at) => at,
                        None => remaining.len(),
                    }
                }
            };
            self.current = start..start + len;
        }
        self.current.clone()
    }
}

impl<'a> SearchCursor<'a> {
    /// Search the entire document with case-sensitive matching.
    pub fn new(text: &'a Text, query: &str) -> Self {
        Self::with_pattern(
            text,
            0..text.len(),
            LiteralPattern::new(query, false),
            false,
        )
    }

    pub fn in_range(
        text: &'a Text,
        query: &str,
        range: Range<usize>,
        options: CursorOptions,
    ) -> Result<Self, SearchError> {
        check_range(text, &range)?;
        Ok(Self::with_pattern(
            text,
            range,
            LiteralPattern::new(query, options.ignore_case),
            options.whole_word,
        ))
    }

    /// Search a range with a custom normalization callback. Call it on the
    /// whole query and each scanned source scalar, after NFKD and before
    /// optional lowercasing. Empty output contributes no matching units.
    /// The callback does not change the original text or byte coordinates.
    ///
    /// A match can be empty when a transform adds a matching suffix after an
    /// unchanged scalar. If a match starts inside a UTF-16 surrogate pair in
    /// the reference, round the start back to the scalar and mark it imprecise.
    ///
    /// # Errors
    ///
    /// Return [`SearchError::InvalidRange`] before calling the callback if
    /// the range is reversed, out of bounds, or not on UTF-8 scalar boundaries.
    pub fn in_range_with_normalizer(
        text: &'a Text,
        query: &str,
        range: Range<usize>,
        options: CursorOptions,
        mut normalize: impl FnMut(&str) -> String + Send + Sync + 'a,
    ) -> Result<Self, SearchError> {
        check_range(text, &range)?;
        let nfkd: String = query.nfkd().collect();
        let pattern = LiteralPattern::from_normalized(
            normalize(&nfkd),
            options.ignore_case,
            query.encode_utf16().count(),
        );
        let mut cursor = Self::with_pattern(text, range, pattern, options.whole_word);
        cursor.normalize = Some(Box::new(normalize));
        Ok(cursor)
    }

    /// Search a range with a candidate test, as in [`Self::with_candidate_test`].
    ///
    /// # Errors
    ///
    /// Return [`SearchError::InvalidRange`] if the range is reversed, out of
    /// bounds, or not on UTF-8 scalar boundaries.
    pub fn in_range_with_test(
        text: &'a Text,
        query: &str,
        range: Range<usize>,
        options: CursorOptions,
        test: impl FnMut(Range<usize>, &'a str, usize) -> bool + Send + Sync + 'a,
    ) -> Result<Self, SearchError> {
        Ok(Self::in_range(text, query, range, options)?.with_candidate_test(test))
    }

    /// Attach a test for each candidate that passes the word check.
    /// The test receives the candidate range, the fragment containing its last
    /// scalar, and the fragment's start. Offsets are original UTF-8 bytes.
    /// Fragments are clipped to the scan range. Stored lines retain content LF
    /// and CR. On raw input each LF is its own fragment.
    /// The candidate can start before the fragment.
    ///
    /// Rejecting a candidate does not discard other possible matches. A later
    /// candidate can overlap it or have the same range after normalization.
    pub fn with_candidate_test(
        mut self,
        mut test: impl FnMut(Range<usize>, &'a str, usize) -> bool + Send + Sync + 'a,
    ) -> Self {
        let mut fragment = self.base..self.base;
        let limit = self.base + self.chars.offset() + self.chars.as_str().len();
        let source = self.source;
        let mut stored = matches!(self.lines, SearchLines::Stored).then(|| {
            self.text
                .cursor_range(self.base, limit)
                .expect("valid scan range")
        });
        self.candidate_test = Some(Box::new(move |hit| {
            while fragment.end < hit.end {
                let start = fragment.end;
                let len = if let Some(cursor) = &mut stored {
                    cursor.next().expect("match within scan range").len()
                } else {
                    let remaining = &source[start..limit];
                    remaining.find('\n').map_or(remaining.len(), |at| at.max(1))
                };
                fragment = start..start + len;
            }
            test(hit, &source[fragment.clone()], fragment.start)
        }));
        self
    }

    fn with_pattern(
        text: &'a Text,
        range: Range<usize>,
        pattern: LiteralPattern,
        whole_word: bool,
    ) -> Self {
        let lines = SearchLines::for_scan(text, &range, None);
        Self::with_filter(text, range, pattern, MatchFilter::new(whole_word), lines)
    }

    pub(super) fn with_filter(
        text: &'a Text,
        range: Range<usize>,
        pattern: LiteralPattern,
        filter: MatchFilter,
        lines: SearchLines,
    ) -> Self {
        let base = range.start;
        let source = text.as_str();
        let fragments = filter.has_whole_word().then(|| Fragments {
            cursor: if lines.breaks_lone_cr()
                || (text.has_explicit_lines() && !matches!(lines, SearchLines::Stored))
            {
                FragmentCursor::Raw {
                    source: &source[..range.end],
                    lone_cr_breaks: lines.breaks_lone_cr(),
                }
            } else {
                FragmentCursor::Native(
                    text.cursor_range(base, range.end)
                        .expect("valid scan range"),
                )
            },
            current: base..base,
        });
        Self {
            text,
            source,
            base,
            chars: source[range].char_indices(),
            pattern,
            filter,
            fragments,
            normalize: None,
            candidate_test: None,
            lines,
            matched: 0,
            starts: VecDeque::new(),
        }
    }

    pub(super) fn selected_text(
        text: &'a Text,
        mut range: Range<usize>,
        pattern: LiteralPattern,
        lines: SearchLines,
    ) -> Self {
        if lines.normalizes_crlf() {
            range.start += usize::from(text.splits_raw_crlf(range.start));
            range.end -= usize::from(text.splits_raw_crlf(range.end));
            range.end = range.end.max(range.start);
        }
        Self::with_filter(text, range, pattern, MatchFilter::new(false), lines)
    }

    /// Find the next match, including matches that overlap the preceding one.
    pub fn next_overlapping(&mut self) -> Option<SearchMatch<'a>> {
        if self.pattern.data.query.is_empty() && self.normalize.is_none() {
            return None;
        }
        while let Some((offset, mut source_char)) = self.chars.next() {
            let start = self.base + offset;
            let mut end = start + source_char.len_utf8();
            if source_char == '\r' && self.lines.normalizes_crlf() {
                let pair = self.chars.as_str().starts_with('\n')
                    && self.lines.projects_pair(self.text, start);
                if pair {
                    self.chars.next();
                    end += 1;
                }
                if pair || self.lines.breaks_lone_cr() {
                    source_char = '\n';
                }
            }
            if let Some(normalize) = &mut self.normalize {
                let mut buf = [0; 4];
                let original = source_char.encode_utf8(&mut buf);
                let mapped = if source_char.is_ascii() {
                    normalize(original)
                } else {
                    let nfkd: String = original.nfkd().collect();
                    normalize(&nfkd)
                };
                let mapped = lower_if(mapped, self.pattern.ignore_case);
                if !self.pattern.data.query.is_empty()
                    && let Some(found) =
                        self.match_scalar(start..end, Some(original), mapped.chars())
                {
                    return Some(found);
                }
                continue;
            }
            if source_char.is_ascii() {
                let ch = if self.pattern.ignore_case {
                    source_char.to_ascii_lowercase()
                } else {
                    source_char
                };
                if let Some(found) = self.step(ch, start..end, true, true) {
                    return Some(found);
                }
                continue;
            }
            let mut buf = [0; 4];
            let norm = source_char.encode_utf8(&mut buf).nfkd();
            let found = if self.pattern.ignore_case {
                self.match_scalar(start..end, None, norm.flat_map(char::to_lowercase))
            } else {
                self.match_scalar(start..end, None, norm)
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn match_scalar(
        &mut self,
        range: Range<usize>,
        original: Option<&str>,
        normalized: impl Iterator<Item = char>,
    ) -> Option<SearchMatch<'a>> {
        let mut chars = normalized.peekable();
        let mut original = original.unwrap_or_default().chars();
        let mut start = range.start;
        let mut precise = true;
        while let Some(ch) = chars.next() {
            if let Some(found) = self.step(ch, start..range.end, precise, chars.peek().is_none()) {
                // An accepted match consumes the rest of its source scalar.
                return Some(found);
            }
            // A custom transform can keep the original scalar as a prefix.
            // In that case, a later unit can start at the next byte boundary.
            if precise && original.next() == Some(ch) {
                start += ch.len_utf8();
            } else {
                precise = false;
            }
        }
        None
    }

    fn step(
        &mut self,
        ch: char,
        range: Range<usize>,
        precise_start: bool,
        precise_end: bool,
    ) -> Option<SearchMatch<'a>> {
        let PatternData { query, fallback } = &*self.pattern.data;
        if self.starts.len() == query.len() {
            self.starts.pop_front();
        }
        self.starts.push_back((range.start, precise_start));
        self.matched = advance(query, fallback, self.matched, ch);
        if self.matched != query.len() {
            return None;
        }
        self.matched = fallback[self.matched - 1];
        let &(start, precise_start) = self.starts.front()?;
        let range = start..range.end;
        if let Some(fragments) = self.fragments.as_mut()
            && !self.filter.matches_literal_word(
                self.text,
                range.clone(),
                fragments.ending_at(range.end),
                self.lines,
            )
        {
            return None;
        }
        if let Some(test) = &mut self.candidate_test
            && !test(range.clone())
        {
            return None;
        }
        let found = SearchMatch {
            text: &self.source[range.clone()],
            range,
            precise: precise_start && precise_end,
            captures: Vec::new(),
        };
        self.filter.accepts(&found).then_some(found)
    }
}

impl<'a> Iterator for SearchCursor<'a> {
    type Item = SearchMatch<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.matched = 0;
        self.next_overlapping()
    }
}

impl FusedIterator for SearchCursor<'_> {}

pub(super) fn fallback_table<T: Copy + Eq>(query: &[T]) -> Vec<usize> {
    let mut fallback = vec![0; query.len()];
    let mut matched = 0;
    for index in 1..query.len() {
        matched = advance(query, &fallback, matched, query[index]);
        fallback[index] = matched;
    }
    fallback
}

pub(super) fn advance<T: Eq>(
    query: &[T],
    fallback: &[usize],
    mut matched: usize,
    unit: T,
) -> usize {
    while matched > 0 && query[matched] != unit {
        matched = fallback[matched - 1];
    }
    matched + usize::from(query[matched] == unit)
}
