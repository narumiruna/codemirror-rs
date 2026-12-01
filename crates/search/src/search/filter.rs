use std::{fmt, ops::Range, sync::Arc};

use crate::{Assoc, CharCategorizer, CharCategory, EditorState, Text, find_cluster_break};

use super::{SearchLines, SearchMatch, take_units};

type Predicate = dyn Fn(&SearchMatch<'_>, &EditorState) -> bool + Send + Sync;

#[derive(Clone)]
pub(super) struct MatchTest(Arc<Predicate>);

impl MatchTest {
    pub(super) fn new(
        test: impl Fn(&SearchMatch<'_>, &EditorState) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(test))
    }
}

impl PartialEq for MatchTest {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for MatchTest {}

impl fmt::Debug for MatchTest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MatchTest(..)")
    }
}

pub(super) struct MatchFilter {
    word_category: Option<CharCategorizer>,
    test: Option<(MatchTest, Arc<EditorState>)>,
}

impl MatchFilter {
    pub(super) fn new(whole_word: bool) -> Self {
        Self {
            word_category: whole_word.then(CharCategorizer::default),
            test: None,
        }
    }

    pub(super) fn for_query(
        whole_word: bool,
        test: Option<&MatchTest>,
        text: &Text,
        state: Option<&EditorState>,
    ) -> Self {
        let word_category = whole_word.then(|| {
            state.map_or_else(CharCategorizer::default, |state| {
                state.char_categorizer(state.selection().main().head())
            })
        });
        let test = test.map(|test| {
            let state = state
                .cloned()
                .unwrap_or_else(|| EditorState::from_text(text.clone()));
            (test.clone(), Arc::new(state))
        });
        Self {
            word_category,
            test,
        }
    }

    pub(super) fn has_whole_word(&self) -> bool {
        self.word_category.is_some()
    }

    pub(super) fn matches_literal_word(
        &self,
        text: &Text,
        range: Range<usize>,
        fragment: Range<usize>,
        lines: SearchLines,
    ) -> bool {
        let source = text.as_str();
        let cat = self.word_category.as_ref().expect("whole-word cursor");
        if fragment.start < range.start && range.end < fragment.end {
            let local = range.start - fragment.start..range.end - fragment.start;
            return word_boundaries(cat, &source[fragment], local, [None; 2]);
        }

        // At either fragment edge, the pin replaces the entire buffer with
        // the match and at most two UTF-16 units of context on each side.
        let Range {
            start: from,
            end: to,
        } = range;
        // Keep the historical raw-context behavior for native cursors.
        let lines = match lines {
            SearchLines::Stored | SearchLines::Default => lines,
            _ => SearchLines::Explicit,
        };
        let (before, left_unit) = context_bytes(text, 0..from, lines, true);
        let (after, right_unit) = context_bytes(text, to..source.len(), lines, false);
        let start = from - before;
        let end = to + after;
        let raw_break = if lines.breaks_lone_cr() { "\r" } else { "\r\n" };
        if left_unit.is_none() && right_unit.is_none() && !source[start..end].contains(raw_break) {
            return word_boundaries(cat, &source[start..end], before..to - start, [None; 2]);
        }

        let mut buffer = String::with_capacity(end - start + 2);
        // A lone surrogate has the cluster behavior of NUL. Track its value
        // separately for categorization and keep it out of native match text.
        if left_unit.is_some() {
            buffer.push('\0');
        }
        buffer.push_str(&lines.project(text, start..from).text);
        let local_start = buffer.len();
        buffer.push_str(&lines.project(text, from..to).text);
        let local = local_start..buffer.len();
        buffer.push_str(&lines.project(text, to..end).text);
        if right_unit.is_some() {
            buffer.push('\0');
        }
        word_boundaries(cat, &buffer, local, [left_unit, right_unit])
    }

    pub(super) fn matches_regexp_word(
        &self,
        input: &str,
        range: Range<usize>,
        split_units: [Option<u16>; 2],
    ) -> bool {
        // The regex word test reads the full match input, not the document
        // context that the literal test can use at a fragment edge.
        self.word_category
            .as_ref()
            .is_none_or(|cat| word_boundaries(cat, input, range, split_units))
    }

    pub(super) fn accepts(&self, found: &SearchMatch<'_>) -> bool {
        self.test
            .as_ref()
            .is_none_or(|(test, state)| (test.0)(found, state))
    }
}

fn context_bytes(
    text: &Text,
    range: Range<usize>,
    lines: SearchLines,
    reverse: bool,
) -> (usize, Option<u16>) {
    let (bytes, extra) = take_units(text, range.clone(), 2, lines, reverse);
    if extra == 0 {
        return (bytes, None);
    }
    let at = if reverse {
        range.end - bytes
    } else {
        range.start + bytes - 4
    };
    let scalar = text.as_str()[at..].chars().next().unwrap();
    let unit = scalar.encode_utf16(&mut [0; 2])[usize::from(reverse)];
    (bytes - 4, Some(unit))
}

fn word_boundaries(
    cat: &CharCategorizer,
    buffer: &str,
    range: Range<usize>,
    [left_unit, right_unit]: [Option<u16>; 2],
) -> bool {
    let is_word = |s| cat.category(s) == CharCategory::Word;
    let before = |at| {
        let start = find_cluster_break(buffer, at, Assoc::Before, true).unwrap();
        let cluster = &buffer[start..at];
        if let Some(unit) = left_unit.filter(|_| start == 0) {
            cat.is_word_unit(unit) || is_word(&cluster[1..])
        } else {
            is_word(cluster)
        }
    };
    let after = |at| {
        let end = find_cluster_break(buffer, at, Assoc::After, true).unwrap();
        let cluster = &buffer[at..end];
        if let Some(unit) = right_unit.filter(|_| end == buffer.len()) {
            cat.is_word_unit(unit) || is_word(&cluster[..cluster.len() - 1])
        } else {
            is_word(cluster)
        }
    };
    (!before(range.start) || !after(range.start)) && (!after(range.end) || !before(range.end))
}
