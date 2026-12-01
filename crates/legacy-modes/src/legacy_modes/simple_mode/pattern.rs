use std::{cell::OnceCell, ops::Range};

use regress::{Flags, Match, Regex};

pub(super) struct Pattern {
    regex: Regex,
    unicode: bool,
}

impl Pattern {
    pub(super) fn new(
        source: &str,
        ignore_case: bool,
        unicode: bool,
    ) -> Result<Self, regress::Error> {
        let pattern = format!("^(?:{source})");
        let flags = Flags {
            icase: ignore_case,
            unicode,
            ..Flags::default()
        };
        let regex = if unicode {
            Regex::with_flags(&pattern, flags)
        } else {
            Regex::from_unicode(pattern.encode_utf16().map(u32::from), flags)
        }?;
        Ok(Self { regex, unicode })
    }

    pub(super) fn find<'a>(&self, input: &'a Input<'_>) -> Option<Found<'a>> {
        let utf16 = if self.unicode { None } else { input.utf16() };
        let matched = if let Some(utf16) = utf16 {
            self.regex.find_from_ucs2(&utf16.units, 0).next()?
        } else {
            self.regex.find(input.text)?
        };
        Some(Found {
            text: input.text,
            matched,
            utf16,
        })
    }

    // An indentation query has no token range to round to a UTF-8 boundary.
    pub(super) fn indent_match_len(&self, units: &[u16]) -> Option<usize> {
        let matched = if self.unicode {
            self.regex.find_from_utf16(units, 0).next()?
        } else {
            self.regex.find_from_ucs2(units, 0).next()?
        };
        let len = matched.end();
        (len != 0).then_some(len)
    }
}

pub(super) struct Input<'a> {
    text: &'a str,
    utf16: OnceCell<Option<Utf16Input>>,
}

impl<'a> Input<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            utf16: OnceCell::new(),
        }
    }

    fn utf16(&self) -> Option<&Utf16Input> {
        self.utf16
            .get_or_init(|| {
                // On BMP-only input, both matchers read the same characters.
                (!self.text.is_ascii() && self.text.bytes().any(|byte| byte >= 0xf0))
                    .then(|| Utf16Input::new(self.text))
            })
            .as_ref()
    }
}

struct Utf16Input {
    units: Vec<u16>,
    // For offsets inside a surrogate pair, store the end of the whole scalar.
    byte_ends: Vec<usize>,
}

impl Utf16Input {
    fn new(text: &str) -> Self {
        let mut units = Vec::new();
        let mut byte_ends = vec![0];
        for (start, ch) in text.char_indices() {
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            byte_ends.extend(std::iter::repeat_n(start + ch.len_utf8(), ch.len_utf16()));
        }
        Self { units, byte_ends }
    }

    fn boundary(&self, unit: usize) -> Option<usize> {
        let end = self.byte_ends[unit];
        (self.byte_ends.get(unit + 1) != Some(&end)).then_some(end)
    }
}

pub(super) struct Found<'a> {
    text: &'a str,
    matched: Match,
    utf16: Option<&'a Utf16Input>,
}

impl Found<'_> {
    pub(super) fn end(&self) -> usize {
        self.byte_end(self.matched.end())
    }

    pub(super) fn split_groups(&self) -> bool {
        self.matched.captures.len() > 1
    }

    pub(super) fn group_ends(&self) -> impl Iterator<Item = usize> + '_ {
        // Upstream consumes capture lengths in order, not capture positions.
        self.matched.captures.iter().scan(0_usize, |end, capture| {
            *end = end.saturating_add(capture.as_ref().map_or(0, Range::len));
            Some(self.byte_end(*end))
        })
    }

    pub(super) fn as_match(&self) -> SimpleMatch<'_> {
        SimpleMatch(self)
    }

    fn byte_end(&self, end: usize) -> usize {
        self.utf16
            .map_or(end, |input| input.byte_ends[end.min(input.units.len())])
    }

    fn capture(&self, range: Range<usize>) -> Option<&str> {
        let range = if let Some(input) = self.utf16 {
            input.boundary(range.start)?..input.boundary(range.end)?
        } else {
            range
        };
        self.text.get(range)
    }
}

/// Captures passed to a token callback. Group zero is the full match.
/// A capture with a boundary inside a surrogate pair has no `&str` value.
#[derive(Clone, Copy)]
pub struct SimpleMatch<'a>(&'a Found<'a>);

impl<'a> SimpleMatch<'a> {
    /// The input suffix at the cursor before the rule matched.
    pub fn input(&self) -> &'a str {
        self.0.text
    }

    pub fn get(&self, index: usize) -> Option<&'a str> {
        self.0
            .matched
            .group(index)
            .and_then(|range| self.0.capture(range))
    }

    pub fn named(&self, name: &str) -> Option<&'a str> {
        self.0
            .matched
            .named_group(name)
            .and_then(|range| self.0.capture(range))
    }

    pub fn captures(&self) -> impl ExactSizeIterator<Item = Option<&'a str>> + '_ {
        self.0
            .matched
            .groups()
            .map(|range| range.and_then(|range| self.0.capture(range)))
    }
}
