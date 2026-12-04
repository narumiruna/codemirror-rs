use std::{cmp::Ordering, collections::HashMap, ops::Range};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::{
    Change, ChangeSet, EditError, EditorState, LINE_SEPARATOR, RangeEdit, SelectionRange, Text,
    Transaction,
    line_projection::{EditorOffsets, NormalizedInput},
};

use super::matcher::{CompletionMatcher, MatchMode};

pub(super) mod utf16;

const UNFILTERED_BASE_SCORE: i64 = 1_000_000_000;
const SECTION_SCORE_STEP: i64 = 100_000;

/// The text and metadata for one completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion<'a> {
    pub label: &'a str,
    /// The label the caller displays, if different from the text to match.
    pub display_label: Option<&'a str>,
    pub sort_text: Option<&'a str>,
    pub detail: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub info: Option<&'a str>,
    /// Text for stock application. If absent or empty, insert `label`.
    pub insert: Option<&'a str>,
    /// Adjust the score for a filtered match. Use values from -99 through 99.
    pub boost: i32,
    pub section: Option<CompletionSection<'a>>,
}

impl<'a> Completion<'a> {
    pub const fn new(label: &'a str) -> Self {
        Self {
            label,
            display_label: None,
            sort_text: None,
            detail: None,
            kind: None,
            info: None,
            insert: None,
            boost: 0,
            section: None,
        }
    }

    pub(super) fn insertion_text(self) -> &'a str {
        self.insert
            .filter(|text| !text.is_empty())
            .unwrap_or(self.label)
    }

    fn sort_key(self) -> &'a str {
        self.sort_text
            .filter(|text| !text.is_empty())
            .unwrap_or(self.label)
    }

    fn specificity(self) -> u8 {
        u8::from(self.insert.is_some_and(|text| !text.is_empty())) * 10
            + u8::from(self.info.is_some_and(|text| !text.is_empty())) * 5
            + u8::from(self.kind.is_some_and(|text| !text.is_empty()))
    }

    fn same_option(self, other: Self) -> bool {
        self.label == other.label
            && self.detail == other.detail
            && (self.kind == other.kind || self.kind.is_none() || other.kind.is_none())
            && self.insert == other.insert
            && self.boost == other.boost
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionSection<'a> {
    pub name: &'a str,
    pub rank: SectionRank,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SectionRank {
    /// Sort explicit ranks from lowest to highest.
    Fixed(i32),
    /// Compare two dynamic sections by their best matching scores.
    Dynamic,
    /// Use the section name when the ranks do not determine the order.
    #[default]
    ByName,
}

/// Candidates from one source and the document range used to filter them.
#[derive(Clone, Debug)]
pub struct CompletionResult<'a> {
    pub range: Range<usize>,
    pub options: &'a [Completion<'a>],
    /// When false, keep these options in source order above filtered options
    /// (subject to section scores) and do not compute highlights.
    pub filter: bool,
}

/// A completion after filtering and sorting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RankedCompletion<'a> {
    pub completion: &'a Completion<'a>,
    /// Document range from the source.
    pub range: Range<usize>,
    /// Matching ranges in `label`, or in the display label when a source
    /// provides them.
    pub match_ranges: Vec<Range<usize>>,
    pub score: i64,
}

impl RankedCompletion<'_> {
    /// Build a transaction to apply this text completion to the current document.
    pub fn transaction(&self, state: &EditorState) -> Result<Transaction, EditError> {
        insert_completion_text(state, self.range.clone(), self.completion.insertion_text())
    }
}

/// Filter and sort completion results. The default tie order follows common
/// English identifier collation and retains source order for equal keys. It
/// does not use the host locale. Use [`rank_completions_by`] for other orders.
pub fn rank_completions<'a>(
    text: &Text,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    rank_completions_by(text, results, mode, compare_completions)
}

/// Filter and sort results, using `compare` to break score ties. Adjacent
/// duplicates are collapsed, with preference for more specific metadata.
pub fn rank_completions_by<'a>(
    text: &Text,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    rank(
        |range| text.slice(range),
        results,
        mode,
        compare,
        |_, _| Vec::new(),
    )
}

pub(super) fn rank<'a, S: AsRef<str>>(
    slice_query: impl Fn(Range<usize>) -> Option<S>,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    mut compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
    mut highlights: impl FnMut(&Completion<'a>, Option<&[Range<usize>]>) -> Vec<Range<usize>>,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    let mut options = Vec::new();
    let mut section_indices = HashMap::new();
    let mut sections = Vec::new();
    for result in results {
        let query = slice_query(result.range.clone()).ok_or(EditError::InvalidRange)?;
        let matcher = result
            .filter
            .then(|| CompletionMatcher::new(query.as_ref(), mode));
        let mut previous_word_match = false;
        for completion in result.options {
            let (score, match_ranges) = if let Some(matcher) = &matcher {
                let Some(found) =
                    matcher.match_in_source(completion.label, &mut previous_word_match)
                else {
                    continue;
                };
                let ranges = if completion.display_label.is_none_or(str::is_empty) {
                    found.ranges
                } else {
                    highlights(completion, Some(&found.ranges))
                };
                (found.score + i64::from(completion.boost), ranges)
            } else {
                (
                    UNFILTERED_BASE_SCORE - options.len() as i64,
                    highlights(completion, None),
                )
            };
            if let Some(section) = completion.section {
                let index = *section_indices.entry(section.name).or_insert_with(|| {
                    let index = sections.len();
                    sections.push(SectionScore {
                        section,
                        best: None,
                    });
                    index
                });
                if result.filter && section.rank == SectionRank::Dynamic {
                    record_dynamic_score(&mut sections[index].best, score);
                }
            }
            options.push(RankedCompletion {
                completion,
                range: result.range.clone(),
                match_ranges,
                score,
            });
        }
    }
    if !sections.is_empty() {
        sort_sections_by(&mut sections, |a, b| {
            compare_section_ranks(a.section.rank, a.best, b.section.rank, b.best).then_with(|| {
                a.section
                    .name
                    .encode_utf16()
                    .cmp(b.section.name.encode_utf16())
            })
        });
        for (index, section) in sections.iter().enumerate() {
            section_indices.insert(section.section.name, index);
        }
        for option in &mut options {
            if let Some(section) = option.completion.section {
                option.score -= (section_indices[section.name] as i64 + 1) * SECTION_SCORE_STEP;
            }
        }
    }
    options.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| compare(a.completion, b.completion))
    });
    let mut ranked = Vec::new();
    let mut previous: Option<&Completion<'_>> = None;
    for option in options {
        if let Some(prev) = previous.filter(|prev| prev.same_option(*option.completion)) {
            previous = Some(option.completion);
            if option.completion.specificity() > prev.specificity()
                && let Some(last) = ranked.last_mut()
            {
                *last = option;
            }
        } else {
            previous = Some(option.completion);
            ranked.push(option);
        }
    }
    Ok(ranked)
}

pub(super) fn compare_completions(a: &Completion<'_>, b: &Completion<'_>) -> Ordering {
    compare_sort_keys(a.sort_key(), b.sort_key())
}

fn compare_sort_keys(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    if a.is_ascii() && b.is_ascii() {
        return a
            .chars()
            .map(primary_weight)
            .cmp(b.chars().map(primary_weight))
            .then_with(|| {
                a.bytes()
                    .map(|byte| byte.is_ascii_uppercase())
                    .cmp(b.bytes().map(|byte| byte.is_ascii_uppercase()))
            });
    }
    let primary = |ch: &char| !is_combining_mark(*ch);
    a.nfd()
        .filter(primary)
        .flat_map(char::to_lowercase)
        .map(primary_weight)
        .cmp(
            b.nfd()
                .filter(primary)
                .flat_map(char::to_lowercase)
                .map(primary_weight),
        )
        .then_with(|| {
            a.nfd()
                .flat_map(char::to_lowercase)
                .cmp(b.nfd().flat_map(char::to_lowercase))
        })
        .then_with(|| a.nfd().map(case_weight).cmp(b.nfd().map(case_weight)))
}

fn primary_weight(ch: char) -> u32 {
    const PUNCTUATION: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    if ch.is_ascii_alphanumeric() {
        ch.to_ascii_lowercase() as u32
    } else if let Some(index) = PUNCTUATION.bytes().position(|byte| char::from(byte) == ch) {
        index as u32
    } else {
        ch as u32 + 128
    }
}

fn case_weight(ch: char) -> (bool, char) {
    (ch.is_uppercase(), ch)
}

struct SectionScore<'a> {
    section: CompletionSection<'a>,
    best: Option<i64>,
}

fn record_dynamic_score(best: &mut Option<i64>, score: i64) {
    // The upstream fallback applies to a missing or zero score.
    *best = Some(score.max(best.filter(|&value| value != 0).unwrap_or(-1_000_000_000)));
}

fn compare_section_ranks(
    a_rank: SectionRank,
    a_best: Option<i64>,
    b_rank: SectionRank,
    b_best: Option<i64>,
) -> Ordering {
    if a_rank == SectionRank::Dynamic
        && b_rank == SectionRank::Dynamic
        && let (Some(a), Some(b)) = (a_best, b_best)
        && a != b
    {
        return b.cmp(&a);
    }
    let number = |rank| match rank {
        SectionRank::Fixed(value) => value,
        _ => 1_000_000_000,
    };
    number(a_rank).cmp(&number(b_rank))
}

fn sort_sections_by<T>(sections: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    let [first, second, ..] = sections else {
        return;
    };
    // Mixed dynamic and unranked sections can form comparison cycles. Use
    // the initial run and stable insertion used by JavaScript for short
    // lists rather than a Rust sort that requires a total order.
    let descending = compare(first, second).is_gt();
    let end = sections
        .windows(2)
        .take_while(|pair| compare(&pair[0], &pair[1]).is_gt() == descending)
        .count()
        + 1;
    if descending {
        sections[..end].reverse();
    }
    binary_insertion_sort_by(sections, end, compare);
}

fn binary_insertion_sort_by<T>(
    sections: &mut [T],
    start: usize,
    compare: impl Fn(&T, &T) -> Ordering,
) {
    for index in start..sections.len() {
        let (mut lo, mut hi) = (0, index);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if compare(&sections[index], &sections[mid]).is_lt() {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        sections[lo..=index].rotate_right(1);
    }
}

/// Replace the source range. For each other selection, use the same relative
/// UTF-16 offsets in the editor document. Skip ranges that cannot be expressed
/// as valid UTF-8 byte ranges or that do not contain the same text. Structured
/// ranges compare the state's serialized line text. In raw text with the
/// default separator, LF, CRLF, and lone CR compare as the same break.
/// If the source range ends at the start of the main selection, also replace
/// the selected text at each applicable range. Parse the inserted string with
/// the state's line separator before mapping carets.
pub fn insert_completion_text(
    state: &EditorState,
    source: Range<usize>,
    insert: &str,
) -> Result<Transaction, EditError> {
    let main = state.selection().main().range();
    let text = state.text();
    let pattern = text.slice(source.clone()).ok_or(EditError::InvalidRange)?;
    let insert = state.to_text(insert);
    let offsets = (state.selection().ranges().len() > 1).then(|| EditorOffsets::for_text(text));
    let structured_pattern = (offsets.is_some() && text.has_explicit_lines()).then(|| {
        state
            .slice_doc(source.clone())
            .expect("validated source range")
    });
    let logical_pattern = if offsets.is_some()
        && !text.has_explicit_lines()
        && pattern.contains(['\r', '\n'])
        && state
            .context()
            .facet(&LINE_SEPARATOR)?
            .as_deref()
            .is_none_or(str::is_empty)
    {
        Some(NormalizedInput::new(pattern).text)
    } else {
        None
    };
    let transaction = state.change_by_range(|selection| {
        let selected = selection.range();
        let target = if selected == main {
            Some((source.start, source.end))
        } else {
            let offsets = offsets.as_ref().expect("secondary selection");
            let main_start = offsets.editor(main.start);
            let selected_start = offsets.editor(selected.start);
            let rebase = |byte| {
                let pos = offsets.editor(byte);
                let mapped = if pos >= main_start {
                    selected_start.checked_add(pos - main_start)
                } else {
                    selected_start.checked_sub(main_start - pos)
                }?;
                Some(offsets.source(mapped))
            };
            rebase(source.start).zip(rebase(source.end))
        };
        let no_edit = RangeEdit {
            changes: ChangeSet::default(),
            selection,
            effects: Vec::new(),
        };
        let Some((start, end)) = target else {
            return Ok(no_edit);
        };
        let Some(candidate) = text.slice(start..end) else {
            return Ok(no_edit);
        };
        let same_text = if let Some(query) = &structured_pattern {
            state.slice_doc(start..end).as_ref() == Some(query)
        } else {
            candidate == pattern
                || logical_pattern
                    .as_ref()
                    .is_some_and(|query| *query == NormalizedInput::new(candidate).text)
        };
        if !same_text {
            return Ok(no_edit);
        }
        let end = if source.end == main.start {
            selected.end
        } else {
            end
        };
        let cursor = start
            .checked_add(insert.len())
            .ok_or(EditError::InvalidRange)?;
        Ok(RangeEdit {
            changes: ChangeSet::single(Change::from_text(start..end, insert.clone()))?,
            selection: SelectionRange::new(cursor, cursor),
            effects: Vec::new(),
        })
    })?;
    Ok(transaction
        .with_user_event("input.complete")
        .with_scroll_into_view())
}
