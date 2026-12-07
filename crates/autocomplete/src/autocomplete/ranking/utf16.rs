use std::{cmp::Ordering, collections::HashMap, ops::Range, sync::Arc};

use codemirror_state::utf16::EditorState;

use crate::EditError;

use super::{
    MatchMode, SECTION_SCORE_STEP, SectionRank, UNFILTERED_BASE_SCORE, binary_insertion_sort_by,
    compare_section_ranks, record_dynamic_score, sort_sections_by,
};
use crate::autocomplete::{
    matcher::{FuzzyMatcher, StrictMatcher},
    snippet::Snippet,
};

/// Text and ranking metadata for one candidate. Each string is an exact
/// sequence of UTF-16 units and can contain unpaired surrogates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion<'a> {
    pub label: &'a [u16],
    /// A nonempty display label suppresses stock highlights without a callback.
    pub display_label: Option<&'a [u16]>,
    pub sort_text: Option<&'a [u16]>,
    pub detail: Option<&'a [u16]>,
    pub kind: Option<&'a [u16]>,
    pub info: Option<&'a [u16]>,
    pub info_markdown: bool,
    /// String-valued `apply`. Stock application falls back to `label` if absent or empty.
    pub insert: Option<&'a [u16]>,
    /// Function-valued apply. Compare by callback identity, not by result.
    pub apply: Option<&'a crate::autocomplete::utf16::CompletionApply>,
    /// A native snippet action. A shared allocation has one apply identity.
    pub snippet: Option<&'a Arc<Snippet>>,
    /// Exact UTF-16 commit keys. `None` inherits the result's keys. An empty
    /// slice disables them. The input route matches only single-unit keys.
    pub commit_characters: Option<&'a [Vec<u16>]>,
    /// Score adjustment for filtered matches. Use -99 through 99.
    /// An absent boost and an explicit zero have the same score but are not duplicates.
    pub boost: Option<i32>,
    pub section: Option<CompletionSection<'a>>,
}

impl<'a> Completion<'a> {
    pub const fn new(label: &'a [u16]) -> Self {
        Self {
            label,
            display_label: None,
            sort_text: None,
            detail: None,
            kind: None,
            info: None,
            info_markdown: false,
            insert: None,
            apply: None,
            snippet: None,
            commit_characters: None,
            boost: None,
            section: None,
        }
    }

    /// Get the input to the stock `compareCompletions` collation: use a
    /// nonempty `sort_text` or fall back to `label`.
    pub fn sort_key(&self) -> &'a [u16] {
        self.sort_text
            .filter(|text| !text.is_empty())
            .unwrap_or(self.label)
    }

    fn specificity(&self) -> u8 {
        u8::from(
            self.apply.is_some()
                || self.snippet.is_some()
                || self.insert.is_some_and(|text| !text.is_empty()),
        ) * 10
            + u8::from(self.info.is_some_and(|text| !text.is_empty())) * 5
            + u8::from(self.kind.is_some_and(|text| !text.is_empty()))
    }

    fn same_option(&self, other: &Self) -> bool {
        self.label == other.label
            && self.detail == other.detail
            && (self.kind == other.kind || self.kind.is_none() || other.kind.is_none())
            && self.apply == other.apply
            && match (self.snippet, other.snippet) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => self.insert == other.insert,
                _ => false,
            }
            && self.boost == other.boost
    }
}

/// Compare sort keys with ICU root collation, preserving lone surrogate order.
pub fn compare_completions(a: &Completion<'_>, b: &Completion<'_>) -> Ordering {
    crate::autocomplete::collation::compare_units(a.sort_key(), b.sort_key())
}

/// A section declaration. The first included candidate with this name in
/// source order supplies the rank. Filtered-out candidates do not declare sections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionSection<'a> {
    pub name: &'a [u16],
    pub rank: SectionRank,
}

/// Candidates from one source, in the order in which they were returned.
#[derive(Clone, Debug)]
pub struct CompletionResult<'a> {
    /// Document range in UTF-16 units. A filtered source uses it as its query.
    pub range: Range<usize>,
    pub options: &'a [Completion<'a>],
    /// When false, do not read `range`, match labels, or add boosts. Only a
    /// custom callback can return highlights.
    pub filter: bool,
}

/// A candidate that survived ranking. It borrows the original option.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RankedCompletion<'a> {
    pub completion: &'a Completion<'a>,
    /// The candidate's source range in document UTF-16 units.
    pub range: Range<usize>,
    /// Ranges in the visible label. A boundary can split a surrogate pair.
    pub match_ranges: Vec<Range<usize>>,
    /// Final score, including the section offset. Higher scores sort first.
    pub score: i64,
}

/// Rank stock string completions without a session or custom highlight callback.
/// Pass the exact document units and source results in source order.
/// Return [`EditError::InvalidRange`] if a filtered source range is reversed or
/// out of bounds. Unfiltered sources keep their ranges without reading the document.
///
/// `compare` must supply a consistent tie order. Equal scores and comparison
/// keys keep input order. Use [`Completion::sort_key`] to implement the pinned
/// `compareCompletions` key choice. This function does not supply locale collation.
/// Deduplication compares adjacent sorted options, not all options for a label.
///
/// Section name order uses UTF-16 units. If either dynamic score is absent,
/// section order falls back to rank and name, even if no dynamic score exists.
/// Mixed sections can form comparison cycles. This uses the pinned replay's
/// short-list V8 sort; other JavaScript engines and long cyclic lists can differ.
///
/// ```
/// use codemirror_autocomplete::autocomplete::utf16::{
///     Completion, CompletionResult, MatchMode, rank_completions_by,
/// };
///
/// let pair = [0xd83d, 0xde00];
/// let sources = [CompletionResult {
///     range: 0..1,
///     options: &[Completion::new(&pair)],
///     filter: true,
/// }];
/// let rows = rank_completions_by(&pair, &sources, MatchMode::Strict, |a, b| {
///     a.sort_key().cmp(b.sort_key()) // Code unit order, not locale collation.
/// })?;
/// assert_eq!(rows[0].match_ranges, vec![0..1]);
/// # Ok::<(), codemirror_state::EditError>(())
/// ```
pub fn rank_completions_by<'a>(
    text: &[u16],
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    rank(
        |range| text.get(range).ok_or(EditError::InvalidRange),
        results,
        mode,
        |_, _, _| None,
        compare,
    )
}

/// Like [`rank_completions_by`], but read each filtered query through
/// [`EditorState::slice_doc`]. Ranges count each stored break as one unit,
/// even if the rendered separator has several units.
pub fn rank_completions_in_state_by<'a>(
    state: &EditorState,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    rank_completions_in_state_with_matches_by(state, results, mode, |_, _, _| None, compare)
}

/// Rank results and let the host compute highlight ranges for visible labels.
/// The callback receives the source index and original completion, in source
/// order before sorting and deduplication. It runs on unfiltered options with
/// no match argument, and on matching filtered options with a nonempty display
/// label and their ordinary label match. Other options keep stock highlights.
///
/// Return `None` if that source has no callback. Returned ranges count exact
/// UTF-16 units in the visible label. A reversed or out-of-bounds range fails
/// the ranking operation. Custom ranges do not affect scores or deduplication.
pub fn rank_completions_in_state_with_matches_by<'a>(
    state: &EditorState,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    get_match: impl FnMut(usize, &Completion<'a>, Option<&[Range<usize>]>) -> Option<Vec<Range<usize>>>,
    compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    rank(
        |range| state.slice_doc(range),
        results,
        mode,
        get_match,
        compare,
    )
}

fn rank<'a, Query: AsRef<[u16]>>(
    mut slice: impl FnMut(Range<usize>) -> Result<Query, EditError>,
    results: &[CompletionResult<'a>],
    mode: MatchMode,
    mut get_match: impl FnMut(
        usize,
        &Completion<'a>,
        Option<&[Range<usize>]>,
    ) -> Option<Vec<Range<usize>>>,
    mut compare: impl FnMut(&Completion<'a>, &Completion<'a>) -> Ordering,
) -> Result<Vec<RankedCompletion<'a>>, EditError> {
    let mut options = Vec::new();
    let mut section_indices = HashMap::new();
    let mut sections = Vec::new();
    for (source, result) in results.iter().enumerate() {
        let query = result
            .filter
            .then(|| slice(result.range.clone()))
            .transpose()?;
        let mut matcher = query.as_ref().map(|query| match mode {
            MatchMode::Fuzzy => Matcher::Fuzzy(FuzzyMatcher::new(query.as_ref())),
            MatchMode::Strict => Matcher::Strict(StrictMatcher::new(query.as_ref())),
        });
        for completion in result.options {
            let (score, match_ranges) = if let Some(matcher) = &mut matcher {
                let found = match matcher {
                    Matcher::Fuzzy(matcher) => matcher.match_label(completion.label),
                    Matcher::Strict(matcher) => matcher.match_label(completion.label),
                };
                let Some(found) = found else { continue };
                let ranges = if completion.display_label.is_none_or(<[u16]>::is_empty) {
                    found.ranges
                } else {
                    checked_matches(
                        completion,
                        get_match(source, completion, Some(&found.ranges)),
                    )?
                };
                (
                    found.score + i64::from(completion.boost.unwrap_or(0)),
                    ranges,
                )
            } else {
                (
                    UNFILTERED_BASE_SCORE - options.len() as i64,
                    checked_matches(completion, get_match(source, completion, None))?,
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
    let compare_sections = |a: &SectionScore<'_>, b: &SectionScore<'_>| {
        compare_section_ranks(a.section.rank, a.best, b.section.rank, b.best)
            .then_with(|| a.section.name.cmp(b.section.name))
    };
    // The replay's V8 uses insertion sort without run detection below eight items.
    if sections.len() < 8 {
        binary_insertion_sort_by(&mut sections, 1, compare_sections);
    } else {
        sort_sections_by(&mut sections, compare_sections);
    }
    for (index, section) in sections.iter().enumerate() {
        section_indices.insert(section.section.name, index);
    }
    for option in &mut options {
        if let Some(section) = option.completion.section {
            option.score -= (section_indices[section.name] as i64 + 1) * SECTION_SCORE_STEP;
        }
    }
    options.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| compare(a.completion, b.completion))
    });

    let mut ranked: Vec<RankedCompletion<'a>> = Vec::new();
    let mut previous: Option<&Completion<'_>> = None;
    for option in options {
        let current = option.completion;
        if let Some(prev) = previous.filter(|prev| prev.same_option(current)) {
            if current.specificity() > prev.specificity() {
                *ranked.last_mut().expect("previous option exists") = option;
            }
        } else {
            ranked.push(option);
        }
        previous = Some(current);
    }
    Ok(ranked)
}

fn checked_matches(
    completion: &Completion<'_>,
    ranges: Option<Vec<Range<usize>>>,
) -> Result<Vec<Range<usize>>, EditError> {
    let ranges = ranges.unwrap_or_default();
    let label = completion
        .display_label
        .filter(|label| !label.is_empty())
        .unwrap_or(completion.label);
    if ranges
        .iter()
        .any(|range| range.start > range.end || range.end > label.len())
    {
        return Err(EditError::InvalidRange);
    }
    Ok(ranges)
}

enum Matcher<'a> {
    Fuzzy(FuzzyMatcher<'a>),
    Strict(StrictMatcher<'a>),
}

struct SectionScore<'a> {
    section: CompletionSection<'a>,
    best: Option<i64>,
}
