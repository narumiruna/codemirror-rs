//! Unit-coordinate selection commands and their host reveal requests.

use std::sync::LazyLock;

use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateEffectType, TransactionPlan,
    },
};

use crate::view::ScrollStrategy;

use super::SearchCursor;

/// Reveal a unit position after accepting a Search command. The host measures
/// and scrolls the viewport. The position maps with before association.
pub static SEARCH_REVEAL: LazyLock<StateEffectType<SearchReveal>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|target: &SearchReveal, changes| {
        Some(SearchReveal {
            position: changes.map_pos(target.position, Assoc::Before, MapMode::Simple)?,
            ..*target
        })
    })
});

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchReveal {
    pub position: usize,
    pub vertical: ScrollStrategy,
}

/// Expand empty ranges to words, or add the next occurrence of all selected
/// text. For expansion, use the word at every head, including nonempty ranges.
/// Otherwise, require equal rendered selections and keep the main range.
/// Search after the last range, then wrap, with pinned normalization and
/// word checks. The added range requests reveal through [`SEARCH_REVEAL`].
/// This never changes the document and is valid in read-only states.
pub fn select_next_occurrence(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let selection = state.selection();
    let ranges = selection.ranges();
    if ranges.iter().any(|range| range.is_empty()) {
        let expanded = ranges
            .iter()
            .map(|range| {
                let head = range.head();
                state.word_range_at(head).map_or_else(
                    || SelectionRange::new(head, head),
                    |word| SelectionRange::new(word.start, word.end),
                )
            })
            .collect();
        let next = EditorSelection::new(expanded, selection.main_index())?;
        if next.equals(selection, false) {
            return Ok(None);
        }
        return Ok(Some(plan(state, next, None)?));
    }
    let query = state.slice_doc(ranges[0].from()..ranges[0].to())?;
    for range in &ranges[1..] {
        if state.slice_doc(range.from()..range.to())? != query {
            return Ok(None);
        }
    }
    let main = selection.main();
    let whole = state.word_range_at(main.head()) == Some(main.from()..main.to());
    let last = ranges.last().expect("nonempty selection");
    let text = state.text();
    let valid = |range: &std::ops::Range<usize>| {
        !whole || state.word_range_at(range.start).as_ref() == Some(range)
    };
    let found = SearchCursor::in_range_normalized(text, &query, last.to()..text.len(), false)?
        .find(|hit| valid(&hit.range));
    let found = if let Some(hit) = found {
        Some(hit)
    } else {
        SearchCursor::in_range_normalized(text, &query, 0..last.from().saturating_sub(1), false)?
            .find(|hit| {
                ranges
                    .binary_search_by_key(&hit.range.start, |range| range.from())
                    .is_err()
                    && valid(&hit.range)
            })
    };
    let Some(hit) = found else { return Ok(None) };
    let next = selection.add_range(SelectionRange::new(hit.range.start, hit.range.end), false);
    Ok(Some(plan(
        state,
        next,
        Some(SearchReveal {
            position: hit.range.end,
            vertical: ScrollStrategy::Nearest,
        }),
    )?))
}

/// Resolve a Go to line submission against the snapshot from when the host
/// opened the dialog. See [`fn@super::super::goto_line`] for the input grammar.
/// Columns count units, so the result can be inside a surrogate pair. The
/// host can map the plan or discard it if the document changed while open.
pub fn goto_line(opening: &EditorState, input: &str) -> Result<Option<TransactionPlan>, EditError> {
    let text = opening.text();
    let origin = text
        .line_at(opening.selection().main().head())
        .expect("valid selection")
        .number;
    let Some((line, column)) =
        super::super::goto_line::target_line(input, origin, text.line_count())
    else {
        return Ok(None);
    };
    let line = text.line(line).expect("clamped logical line");
    let position = line.range.start + column.min(line.range.len());
    Ok(Some(plan(
        opening,
        EditorSelection::single(position, position),
        Some(SearchReveal {
            position,
            vertical: ScrollStrategy::Center,
        }),
    )?))
}

fn plan(
    state: &EditorState,
    selection: EditorSelection,
    reveal: Option<SearchReveal>,
) -> Result<TransactionPlan, EditError> {
    Ok(TransactionPlan {
        selection: Some(selection),
        effects: reveal
            .map(|target| SEARCH_REVEAL.of(target))
            .into_iter()
            .collect(),
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), [])?)
    })
}
