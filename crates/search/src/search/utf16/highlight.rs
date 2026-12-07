//! Calculate unit-coordinate search marks for host-supplied visible ranges.

use std::{ops::Range, sync::LazyLock};

use codemirror_state::{
    CharCategory, ConfigurationError, EditError,
    utf16::{CharCategorizer, EditorState, Extension, Facet, StateField, StateFieldOptions},
};

use super::{
    super::selection::{MatchOptions, combine_match_options},
    HighlightSelectionOptions, RegExpCommandError, SearchCursor, SelectionMatchConfig,
    query_state::stored_query,
    search_panel_open,
};

const REGEXP_MARGIN: usize = 250;

/// A search highlight before host clipping and drawing. Empty regex matches
/// have zero width. `selected` means that a selection has these exact bounds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHighlight {
    pub range: Range<usize>,
    pub selected: bool,
}

/// Calculate the installed query's highlights while the panel is open.
/// Give the visible ranges in ascending order, without overlap. Windows
/// less than 500 units apart share a scan. Extend each window by 250 units
/// for regex or by the unescaped query length for literal text. Return full
/// match ranges, including matches outside a visible range but in its scan
/// margin. The host clips and paints the marks.
pub fn highlight_search_matches(
    state: &EditorState,
    visible: &[Range<usize>],
) -> Result<Vec<SearchHighlight>, RegExpCommandError> {
    let len = state.text().len();
    validate_windows(len, visible)?;
    if !search_panel_open(state) {
        return Ok(Vec::new());
    }
    let Some(query) = stored_query(state).filter(|query| query.is_valid()) else {
        return Ok(Vec::new());
    };
    let margin = if query.options().regexp {
        REGEXP_MARGIN
    } else {
        query.literal_len()
    };
    let mut result = Vec::new();
    let mut ranges = visible.iter().peekable();
    while let Some(range) = ranges.next() {
        let mut end = range.end;
        while let Some(next) = ranges.next_if(|next| next.start - end < 2 * REGEXP_MARGIN) {
            end = next.end;
        }
        let scan = range.start.saturating_sub(margin)..end.saturating_add(margin).min(len);
        let mut cursor = query.cursor(state, scan)?;
        while let Some(hit) = cursor.try_next()? {
            result.push(SearchHighlight {
                selected: state.selection().ranges().iter().any(|selection| {
                    selection.from() == hit.range.start && selection.to() == hit.range.end
                }),
                range: hit.range,
            });
        }
    }
    Ok(result)
}

/// A selection-match highlight. `main` identifies the word at an empty
/// selection. The host owns drawing and overlap with Find highlights.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionMatch {
    pub range: Range<usize>,
    pub main: bool,
}

static MATCH_OPTIONS: LazyLock<Facet<SelectionMatchConfig, MatchOptions>> =
    LazyLock::new(|| Facet::new(combine_match_options));
static MATCH_CONFIG: LazyLock<StateField<HighlightSelectionOptions>> = LazyLock::new(|| {
    StateField::define(
        |state| *state.facet(&MATCH_OPTIONS)?,
        |_, update| *update.state().facet(&MATCH_OPTIONS)?,
        StateFieldOptions::default().compare(PartialEq::eq),
    )
});

/// Configure selection-match marks. Use the minimum of explicit lengths
/// and caps, and OR the cursor flags. Conflicting explicit `whole_words`
/// values reject the configuration.
pub fn selection_match_extension(config: SelectionMatchConfig) -> Extension {
    Extension::group([
        MATCH_OPTIONS.of(config),
        (&*MATCH_CONFIG).into(),
        codemirror_view::view::stock_paint::BasePaint::SelectionMatch.extension_utf16(),
    ])
}

/// Read the merged selection-match options, or `None` if not installed.
pub fn selection_match_options(
    state: &EditorState,
) -> Result<Option<HighlightSelectionOptions>, ConfigurationError> {
    Ok(state.field(&MATCH_CONFIG)?.as_deref().copied())
}

/// Return marks from the installed configuration, or none if not installed.
pub fn selection_match_decorations(
    state: &EditorState,
    visible: &[Range<usize>],
) -> Result<Vec<SelectionMatch>, EditError> {
    match selection_match_options(state)? {
        Some(options) => highlight_selection_matches(state, visible, options),
        None => Ok(Vec::new()),
    }
}

/// Find highlights for one selection. Each visible range is searched
/// independently, without the margin used for Find. Use the configured
/// separator when reading the selection and testing word boundaries.
/// If the number of marks exceeds the limit, return no marks.
pub fn highlight_selection_matches(
    state: &EditorState,
    visible: &[Range<usize>],
    options: HighlightSelectionOptions,
) -> Result<Vec<SelectionMatch>, EditError> {
    let text = state.text();
    validate_windows(text.len(), visible)?;
    if state.selection().ranges().len() != 1 {
        return Ok(Vec::new());
    }
    let selected = state.selection().main();
    let original = selected.from()..selected.to();
    let is_caret = original.is_empty();
    let query = if is_caret {
        if !options.highlight_word_around_cursor {
            return Ok(Vec::new());
        }
        let Some(word) = state.word_range_at(selected.head()) else {
            return Ok(Vec::new());
        };
        word
    } else {
        if original.len() < options.min_selection_length || original.len() > 200 {
            return Ok(Vec::new());
        }
        original.clone()
    };
    let categorizer =
        (is_caret || options.whole_words).then(|| state.char_categorizer(selected.head()));
    if !is_caret
        && let Some(cat) = &categorizer
        && (!outside_word_edges(state, cat, &query)?
            || !unit_is_word(state, cat, query.start)?
            || !unit_is_word(state, cat, query.end - 1)?)
    {
        return Ok(Vec::new());
    }
    let query = state.slice_doc(query)?;
    let mut marks = Vec::new();
    for range in visible {
        for hit in SearchCursor::in_range_normalized(text, &query, range.clone(), false)? {
            if let Some(cat) = &categorizer
                && !outside_word_edges(state, cat, &hit.range)?
            {
                continue;
            }
            let main =
                is_caret && hit.range.start <= original.start && hit.range.end >= original.start;
            if main || hit.range.start >= original.end || hit.range.end <= original.start {
                if marks.len() == options.max_matches {
                    return Ok(Vec::new());
                }
                marks.push(SelectionMatch {
                    range: hit.range,
                    main,
                });
            }
        }
    }
    Ok(marks)
}

fn unit_is_word(
    state: &EditorState,
    cat: &CharCategorizer,
    from: usize,
) -> Result<bool, EditError> {
    Ok(cat.category(&state.slice_doc(from..from + 1)?) == CharCategory::Word)
}

fn outside_word_edges(
    state: &EditorState,
    cat: &CharCategorizer,
    range: &Range<usize>,
) -> Result<bool, EditError> {
    Ok(
        (range.start == 0 || !unit_is_word(state, cat, range.start - 1)?)
            && (range.end == state.text().len() || !unit_is_word(state, cat, range.end)?),
    )
}

fn validate_windows(len: usize, visible: &[Range<usize>]) -> Result<(), EditError> {
    if visible
        .iter()
        .any(|range| range.start > range.end || range.end > len)
        || visible.windows(2).any(|pair| pair[0].end > pair[1].start)
    {
        Err(EditError::InvalidRange)
    } else {
        Ok(())
    }
}
