use std::{iter, ops::Range};

use codemirror_state::utf16::{code_point_at, code_point_size};

const GAP: i64 = -1100;
const NOT_START: i64 = -700;
const CASE_FOLD: i64 = -200;
const BY_WORD: i64 = -100;
const NOT_FULL: i64 = -100;
const SCAN_LIMIT: usize = 200;

/// How a completion label must match the input.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MatchMode {
    #[default]
    Fuzzy,
    Strict,
}

/// The score and matching ranges in a completion label. The matcher determines
/// whether the ranges use UTF-8 byte offsets or UTF-16 code unit offsets.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionMatch {
    /// Higher scores indicate better matches.
    pub score: i64,
    pub ranges: Vec<Range<usize>>,
}

/// A reusable completion pattern. Strict matching only accepts prefixes.
/// Fuzzy matching also accepts substrings, word initials, and some split matches.
#[derive(Debug)]
pub struct CompletionMatcher<'a> {
    pattern: &'a str,
    units: usize,
    prepared: Pattern,
}

#[derive(Debug)]
enum Pattern {
    Fuzzy(Vec<(u32, u32)>),
    Strict(String),
}

impl<'a> CompletionMatcher<'a> {
    pub fn new(pattern: &'a str, mode: MatchMode) -> Self {
        let prepared = match mode {
            MatchMode::Fuzzy => {
                Pattern::Fuzzy(pattern.chars().map(|ch| (ch as u32, fold(ch))).collect())
            }
            MatchMode::Strict => Pattern::Strict(pattern.to_lowercase()),
        };
        Self {
            pattern,
            units: pattern.encode_utf16().count(),
            prepared,
        }
    }

    /// Match one label independently. Scores use UTF-16 length units, but
    /// highlight ranges cover complete UTF-8 scalars.
    pub fn match_label(&self, label: &str) -> Option<CompletionMatch> {
        self.match_in_source(label, &mut false)
    }

    pub(super) fn match_in_source(
        &self,
        label: &str,
        previous_word_match: &mut bool,
    ) -> Option<CompletionMatch> {
        match &self.prepared {
            Pattern::Fuzzy(chars) => self.fuzzy(label, chars, previous_word_match),
            Pattern::Strict(folded) => self.strict(label, folded),
        }
    }

    fn strict(&self, label: &str, folded: &str) -> Option<CompletionMatch> {
        let mut units = 0;
        let mut end = 0;
        for ch in label.chars() {
            if units >= self.units {
                break;
            }
            units += ch.len_utf16();
            end += ch.len_utf8();
        }
        if units != self.units {
            return None;
        }
        let prefix = &label[..end];
        let score = if prefix == self.pattern {
            0
        } else if prefix.to_lowercase() == folded {
            CASE_FOLD
        } else {
            return None;
        };
        Some(one_range(
            score + prefix_penalty(end == label.len()),
            0..end,
        ))
    }

    fn fuzzy(
        &self,
        label: &str,
        chars: &[(u32, u32)],
        previous_word_match: &mut bool,
    ) -> Option<CompletionMatch> {
        if chars.is_empty() {
            return Some(empty_fuzzy_match());
        }
        let word_units = label.encode_utf16().count();
        if word_units < self.units {
            return None;
        }
        if let [pair] = chars {
            let first = label.chars().next()?;
            let end = first.len_utf8();
            return single_match(first as u32, *pair, end, label.len());
        }
        let end = self.pattern.len();
        let direct = label.find(self.pattern).map(|at| at..at + end);
        if direct.as_ref().is_some_and(|range| range.start == 0) {
            return Some(one_range(prefix_penalty(end == label.len()), 0..end));
        }
        let points = label.char_indices().map(|(at, ch)| {
            let end = at + ch.len_utf8();
            // Byte highlights cover complete scalars, even when upstream clips
            // the adjacent highlight after one unit.
            ScanPoint {
                at,
                code: ch as u32,
                end,
                adjacent_end: end,
            }
        });
        scan_fuzzy(
            chars,
            direct,
            word_units,
            label.bytes().any(|byte| byte.is_ascii_lowercase()),
            points,
            previous_word_match,
        )
    }
}

/// A fuzzy matcher for exact UTF-16 input, including lone surrogates.
/// Use one instance per completion source and match its labels in source order.
#[derive(Debug)]
pub struct FuzzyMatcher<'a> {
    pattern: &'a [u16],
    chars: Vec<(u32, u32)>,
    previous_word_match: bool,
}

impl<'a> FuzzyMatcher<'a> {
    pub fn new(pattern: &'a [u16]) -> Self {
        Self {
            pattern,
            chars: utf16_points(pattern)
                .map(|(_, code)| (code, char::from_u32(code).map_or(code, fold)))
                .collect(),
            previous_word_match: false,
        }
    }

    /// Match a label and return exact UTF-16 offsets, which can split a pair.
    pub fn match_label(&mut self, label: &[u16]) -> Option<CompletionMatch> {
        let units = self.pattern.len();
        if units == 0 {
            return Some(empty_fuzzy_match());
        }
        if label.len() < units {
            return None;
        }
        if let [pair] = self.chars.as_slice() {
            let first = code_point_at(label, 0)?;
            return single_match(first, *pair, code_point_size(first), label.len());
        }
        // A literal search works on units and may start or end inside a pair.
        let direct = label
            .windows(units)
            .position(|part| part == self.pattern)
            .map(|at| at..at + units);
        if direct.as_ref().is_some_and(|range| range.start == 0) {
            return Some(one_range(prefix_penalty(units == label.len()), 0..units));
        }
        // Word and split matches use code point widths only for astral patterns.
        // Adjacent matches end one unit after the last matched point starts.
        let astral = units != self.chars.len();
        let points = utf16_points(label).map(|(at, code)| ScanPoint {
            at,
            code,
            end: at + if astral { code_point_size(code) } else { 1 },
            adjacent_end: at + 1,
        });
        scan_fuzzy(
            &self.chars,
            direct,
            label.len(),
            label.iter().any(|unit| (0x61..=0x7a).contains(unit)),
            points,
            &mut self.previous_word_match,
        )
    }
}

/// A prefix matcher for exact UTF-16 input, including lone surrogates.
#[derive(Debug)]
pub struct StrictMatcher<'a> {
    pattern: &'a [u16],
    folded: Vec<u16>,
}

impl<'a> StrictMatcher<'a> {
    pub fn new(pattern: &'a [u16]) -> Self {
        Self {
            pattern,
            folded: lowercase_utf16(pattern),
        }
    }

    /// Match a prefix of the original pattern's length in UTF-16 units.
    /// The returned range can split a surrogate pair.
    pub fn match_label(&self, label: &[u16]) -> Option<CompletionMatch> {
        let end = self.pattern.len();
        let prefix = label.get(..end)?;
        let score = if prefix == self.pattern {
            0
        } else if lowercase_utf16(prefix) == self.folded {
            CASE_FOLD
        } else {
            return None;
        };
        Some(one_range(
            score + prefix_penalty(end == label.len()),
            0..end,
        ))
    }
}

fn utf16_points(units: &[u16]) -> impl Iterator<Item = (usize, u32)> + '_ {
    let mut at = 0;
    iter::from_fn(move || {
        let code = code_point_at(units, at)?;
        let point = (at, code);
        at += code_point_size(code);
        Some(point)
    })
}

fn lowercase_utf16(units: &[u16]) -> Vec<u16> {
    let mut lowered = Vec::with_capacity(units.len());
    let mut run = String::new();
    for point in char::decode_utf16(units.iter().copied()) {
        match point {
            Ok(ch) => run.push(ch),
            Err(lone) => {
                // A lone surrogate ends the casing context. Lowercase whole
                // scalar runs to keep expansions and contextual final sigma.
                lowered.extend(run.to_lowercase().encode_utf16());
                run.clear();
                lowered.push(lone.unpaired_surrogate());
            }
        }
    }
    lowered.extend(run.to_lowercase().encode_utf16());
    lowered
}

struct ScanPoint {
    at: usize,
    code: u32,
    end: usize,
    adjacent_end: usize,
}

/// Scan and score both representations. The caller supplies highlight ends in
/// its own offset units. The scan limit and scores always use UTF-16 units.
fn scan_fuzzy(
    chars: &[(u32, u32)],
    direct: Option<Range<usize>>,
    word_units: usize,
    has_lower: bool,
    mut points: impl Iterator<Item = ScanPoint>,
    previous_word_match: &mut bool,
) -> Option<CompletionMatch> {
    let mut any = Vec::new();
    let mut by_word = Vec::new();
    let mut by_word_folded = false;
    let mut word_adjacent = true;
    let mut adjacent_count = 0;
    let mut adjacent = 0..0;
    let mut adjacent_end_units = 0;
    let mut prev_type = WordType::Other;
    let mut scanned = 0;
    while scanned < SCAN_LIMIT {
        let Some(ScanPoint {
            at,
            code,
            end,
            adjacent_end,
        }) = points.next()
        else {
            break;
        };
        if direct.is_none() {
            if chars.get(any.len()).is_some_and(|&pair| hits(code, pair)) {
                any.push(at..end);
            }
            if let Some(&pair) = chars.get(adjacent_count) {
                if hits(code, pair) {
                    if adjacent_count == 0 {
                        adjacent.start = at;
                    }
                    adjacent.end = adjacent_end;
                    adjacent_end_units = scanned + 1;
                    adjacent_count += 1;
                } else {
                    adjacent_count = 0;
                }
            }
        }
        let kind = char::from_u32(code).map_or(WordType::Other, word_type);
        if by_word.len() < chars.len()
            && (at == 0
                || (kind == WordType::Upper && has_lower)
                || (prev_type == WordType::Other && kind != WordType::Other))
        {
            let pair = chars[by_word.len()];
            if hits(code, pair) {
                by_word.push(at..end);
                by_word_folded |= code != pair.0;
                if by_word.len() == chars.len() {
                    break;
                }
            } else if *previous_word_match || !by_word.is_empty() {
                word_adjacent = false;
            }
        }
        prev_type = kind;
        scanned += code_point_size(code);
    }
    if direct.is_none() && any.len() < chars.len() {
        return None;
    }
    // Upstream's word scan only runs after a match is possible. It tests the
    // reused buffer's length, which can stay nonzero even if a label returns no match.
    *previous_word_match |= !by_word.is_empty();
    let length = i64::try_from(word_units).ok()?;
    let by_word_score = BY_WORD + if by_word_folded { CASE_FOLD } else { 0 };
    if by_word.len() == chars.len() && by_word[0].start == 0 && word_adjacent {
        Some(coalesce(by_word_score - length, by_word))
    } else if adjacent_count == chars.len() && adjacent.start == 0 {
        Some(one_range(
            CASE_FOLD - length + prefix_penalty(adjacent_end_units == word_units),
            adjacent,
        ))
    } else if let Some(range) = direct {
        Some(one_range(NOT_START - length, range))
    } else if adjacent_count == chars.len() {
        Some(one_range(CASE_FOLD + NOT_START - length, adjacent))
    } else if by_word.len() == chars.len() {
        let gap = if word_adjacent { 0 } else { GAP };
        Some(coalesce(by_word_score + NOT_START + gap - length, by_word))
    } else if chars.len() > 2 {
        let start = if any[0].start == 0 { 0 } else { NOT_START };
        Some(coalesce(start + CASE_FOLD + GAP - length, any))
    } else {
        None
    }
}

fn empty_fuzzy_match() -> CompletionMatch {
    CompletionMatch {
        score: NOT_FULL,
        ranges: Vec::new(),
    }
}

fn single_match(
    code: u32,
    (exact, folded): (u32, u32),
    end: usize,
    len: usize,
) -> Option<CompletionMatch> {
    let score = if code == exact {
        0
    } else if code == folded {
        CASE_FOLD
    } else {
        return None;
    };
    Some(one_range(score + prefix_penalty(end == len), 0..end))
}

fn prefix_penalty(full: bool) -> i64 {
    if full { 0 } else { NOT_FULL }
}

fn one_range(score: i64, range: Range<usize>) -> CompletionMatch {
    CompletionMatch {
        score,
        ranges: iter::once(range).collect(),
    }
}

fn coalesce(score: i64, ranges: Vec<Range<usize>>) -> CompletionMatch {
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && last.end == range.start
        {
            last.end = range.end;
        } else {
            merged.push(range);
        }
    }
    CompletionMatch {
        score,
        ranges: merged,
    }
}

fn hits(code: u32, (exact, folded): (u32, u32)) -> bool {
    code == exact || code == folded
}

fn fold(ch: char) -> u32 {
    let mut upper = ch.to_uppercase();
    let first = upper.next().unwrap_or(ch);
    if first == ch && upper.next().is_none() {
        ch.to_lowercase().next().unwrap_or(ch) as u32
    } else {
        first as u32
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum WordType {
    Other,
    Upper,
    Lower,
}

fn word_type(ch: char) -> WordType {
    if ch.is_ascii_uppercase() || (ch >= '\u{ff}' && !ch.to_lowercase().eq(iter::once(ch))) {
        WordType::Upper
    } else if ch.is_ascii_lowercase()
        || ch.is_ascii_digit()
        || (ch >= '\u{ff}' && !ch.to_uppercase().eq(iter::once(ch)))
    {
        WordType::Lower
    } else {
        WordType::Other
    }
}
