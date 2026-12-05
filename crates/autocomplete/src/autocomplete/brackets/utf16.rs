//! Close brackets without converting text or offsets to UTF-8.
//!
//! Install [`close_brackets`] to handle ordinary view input and track inserted
//! closes. A state-only host can call [`handle_input`] directly. Bind Backspace
//! to [`delete_bracket_pair`] to delete pairs.
//! These functions resolve transaction hooks and return a plan for the host
//! to apply and reveal. `None` leaves the event to the next handler.
//!
//! ```
//! use codemirror_autocomplete::brackets::utf16::{close_brackets, handle_input};
//! use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};
//!
//! let state = EditorState::new_with_extensions(
//!     TextInput::Units(&[]), EditorSelection::single(0, 0), close_brackets(),
//! )?;
//! let plan = handle_input(&state, 0..0, &[u16::from(b'(')], false)?.unwrap();
//! let next = plan.apply(&state)?.state;
//! assert_eq!(next.text().to_units(), [u16::from(b'('), u16::from(b')')]);
//! assert_eq!(next.selection().main().head(), 1);
//! # Ok::<(), codemirror_state::EditError>(())
//! ```

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Annotation, Assoc, ConfigurationError, EditError,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, Facet, LanguageData,
        PreparedTransaction, RangeEdit, SelectionRange, StateContext, Text, TextInput,
        TransactionPlan, TransactionSpec, code_point_at, code_point_size, from_code_point,
        language_data_provider,
    },
};

use codemirror_view::view::utf16::{InputHandling, input_handler};

pub use super::CloseBracketSyntax;
use super::{closing_code_point, space};

mod quotes;
mod tracking;

const OPEN: &[&[u16]] = &[&[0x28], &[0x5b], &[0x7b], &[0x27], &[0x22]];
const BEFORE: &[u16] = &[0x29, 0x5d, 0x7d, 0x3a, 0x3b, 0x3e];

type CommandResult = Result<Option<TransactionPlan>, EditError>;
type SyntaxProvider =
    Arc<dyn Fn(&EditorState, &mut dyn FnMut(&dyn CloseBracketSyntax)) + Send + Sync>;

static SYNTAX: LazyLock<Facet<SyntaxProvider, Vec<SyntaxProvider>>> = LazyLock::new(Facet::collect);

/// Language settings measured in UTF-16 code units.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloseBracketData {
    /// Opening tokens. `None` uses the default list. An empty list disables pairing.
    pub brackets: Option<Vec<Vec<u16>>>,
    /// Pair asymmetric brackets before these characters, as well as whitespace
    /// and EOF. `None` or an empty string uses the default.
    pub before: Option<Vec<u16>>,
    /// Recognized prefixes immediately before a string's opening quote.
    pub string_prefixes: Vec<Vec<u16>>,
}

/// Provide `closeBrackets` language data. Query at the main head, on the
/// preceding side. The first typed value in provider order controls all ranges.
pub fn close_bracket_data(
    provider: impl Fn(&StateContext<'_>, usize) -> Option<Arc<CloseBracketData>> + Send + Sync + 'static,
) -> Extension {
    language_data_provider(move |state, at, _| {
        provider(state, at)
            .map(|data| Arc::new(LanguageData::default().with_shared("closeBrackets", data)))
            .into_iter()
            .collect()
    })
}

/// Supply optional syntax in UTF-16 coordinates. Only the first provider in
/// extension order is called. Call the visitor at most once with the current
/// tree. An absent tree uses the character and tracking rules alone.
pub fn close_bracket_syntax_provider(
    provider: impl Fn(&EditorState, &mut dyn FnMut(&dyn CloseBracketSyntax)) + Send + Sync + 'static,
) -> Extension {
    SYNTAX.of(Arc::new(provider))
}

/// Handle ordinary view input and track automatically inserted closes.
/// The host must route composition separately. This adds no Backspace binding.
pub fn close_brackets() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            input_handler(|input| {
                if input.text().len() > 2 {
                    return Ok(InputHandling::Pass);
                }
                let candidate = prepare_input(
                    input.state(),
                    input.range(),
                    &input.text().to_units(),
                    false,
                )?;
                Ok(candidate.map_or(InputHandling::Pass, |edit| {
                    InputHandling::Propose(Box::new(edit))
                }))
            }),
            tracking::extension(),
        ])
    });
    EXTENSION.clone()
}

/// Return whether the close-bracket tracker is installed.
pub fn close_brackets_enabled(state: &EditorState) -> Result<bool, ConfigurationError> {
    Ok(tracking::get(state)?.is_some())
}

/// Handle typed input only when the tracker is installed, the state is
/// writable, and `range` is the main selection's normalized range. Accept at
/// most one code point (including an unpaired surrogate). The host supplies
/// the platform's composition guard as `composition_active`.
pub fn handle_input(
    state: &EditorState,
    range: Range<usize>,
    input: &[u16],
    composition_active: bool,
) -> CommandResult {
    prepare_input(state, range, input, composition_active)
        .map(|edit| edit.map(PreparedTransaction::into_plan))
}

fn prepare_input<'a>(
    state: &'a EditorState,
    range: Range<usize>,
    input: &[u16],
    composition_active: bool,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let main = state.selection().main();
    if composition_active
        || state.read_only()
        || range != (main.from()..main.to())
        || input.len() > 2
        || input.len() == 2 && code_point_at(input, 0).is_some_and(|cp| code_point_size(cp) == 1)
        || !close_brackets_enabled(state)?
    {
        return Ok(None);
    }
    prepare_bracket(state, input)
}

/// Resolve programmatic bracket input for every range or return `None`.
/// Unlike [`handle_input`], this does not check read-only or composition and
/// can accept a multi-character token. Without the tracker, insertion can
/// still pair or surround but cannot skip a close.
pub fn insert_bracket(state: &EditorState, bracket: &[u16]) -> CommandResult {
    prepare_bracket(state, bracket).map(|edit| edit.map(PreparedTransaction::into_plan))
}

fn prepare_bracket<'a>(
    state: &'a EditorState,
    bracket: &[u16],
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let data = configuration(state)?;
    let tracked = tracking::get(state)?;
    let tracked_at = |pos| tracked.as_deref().is_some_and(|set| set.at(pos));
    for open in tokens(data.as_deref()) {
        let close = closing(open);
        if bracket == open {
            if close == open {
                let data = data.as_deref();
                let triple = open.repeat(3);
                let allow_triple = tokens(data).any(|tok| tok == triple);
                let prefixes = data.map_or(&[][..], |data| &data.string_prefixes);
                let run = |syntax: Option<&dyn CloseBracketSyntax>| {
                    edit_all(state, "input.type", &[], |range| {
                        if range.is_empty() {
                            quotes::insert(
                                state,
                                range.head(),
                                open,
                                allow_triple,
                                prefixes,
                                tracked_at(range.head()),
                                syntax,
                            )
                        } else {
                            Ok(Some(surround(state, range, open, open)?))
                        }
                    })
                };
                let mut result = None;
                if let Some(provider) = state.facet(&SYNTAX)?.first() {
                    provider(state, &mut |syntax| {
                        result.get_or_insert_with(|| run(Some(syntax)));
                    });
                }
                return result.unwrap_or_else(|| run(None));
            }
            let before = data
                .as_deref()
                .and_then(|data| data.before.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or(BEFORE);
            return edit_all(state, "input.type", &[], |range| {
                if !range.is_empty() {
                    return Ok(Some(surround(state, range, open, &close)?));
                }
                let pos = range.head();
                let next = next_char(state.text(), pos);
                if next.is_empty()
                    || code_point_at(&next, 0)
                        .and_then(char::from_u32)
                        .is_some_and(space)
                    || before.windows(next.len()).any(|chars| chars == next)
                {
                    Ok(Some(pair(state, pos, open, &close)?))
                } else {
                    Ok(None)
                }
            });
        }
        if bracket == close && tracked_at(state.selection().main().from()) {
            return edit_all(state, "input.type", &[], |range| {
                let pos = range.head();
                if range.is_empty() && next_char(state.text(), pos) == close {
                    Ok(Some(skip(state, pos, &close)?))
                } else {
                    Ok(None)
                }
            });
        }
    }
    Ok(None)
}

/// Delete a pair at every caret, including pairs that were not tracked.
/// Return `None` if any range fails or if the state is read-only.
pub fn delete_bracket_pair(state: &EditorState) -> CommandResult {
    prepare_delete_bracket_pair(state, &[]).map(|edit| edit.map(PreparedTransaction::into_plan))
}

/// Prepare pair deletion for checked dispatch without resolving hooks again.
/// Pass host annotations, such as the key event time, before filters run.
pub fn prepare_delete_bracket_pair<'a>(
    state: &'a EditorState,
    annotations: &[Annotation],
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let data = configuration(state)?;
    edit_all(state, "delete.backward", annotations, |range| {
        if !range.is_empty() {
            return Ok(None);
        }
        let pos = range.head();
        let open = prev_char(state.text(), pos);
        if !tokens(data.as_deref()).any(|tok| tok == open)
            || next_char(state.text(), pos) != closing(&open)
        {
            return Ok(None);
        }
        // The command uses the opening token's width on both sides. That
        // matters when an opening BMP unit closes with a supplementary pair.
        let start = pos - open.len();
        Ok(Some(edit(
            state,
            [(start..pos + open.len(), &[])],
            cursor(start),
            None,
        )?))
    })
}

fn configuration(state: &EditorState) -> Result<Option<Arc<CloseBracketData>>, ConfigurationError> {
    let head = state.selection().main().head();
    Ok(state
        .language_data_objects(head, Assoc::Before)?
        .iter()
        .find_map(|record| record.get_shared::<CloseBracketData>("closeBrackets")))
}

fn tokens(data: Option<&CloseBracketData>) -> impl Iterator<Item = &[u16]> {
    let configured = data.and_then(|data| data.brackets.as_deref());
    let defaults = if configured.is_none() { OPEN } else { &[] };
    configured
        .unwrap_or_default()
        .iter()
        .map(Vec::as_slice)
        .chain(defaults.iter().copied())
}

fn closing(open: &[u16]) -> Vec<u16> {
    let close = code_point_at(open, 0).map_or(0x10000, closing_code_point);
    match from_code_point(close) {
        Some(units) => units.collect(),
        // The pinned encoder wraps the lead unit when U+10FFFF is incremented.
        None => vec![0xdc00, 0xdc00],
    }
}

fn next_char(text: &Text, pos: usize) -> Vec<u16> {
    let mut units = text
        .iter_units(pos..(pos + 2).min(text.len()))
        .expect("caret is in bounds")
        .collect::<Vec<_>>();
    if let Some(cp) = code_point_at(&units, 0) {
        units.truncate(code_point_size(cp));
    }
    units
}

fn prev_char(text: &Text, pos: usize) -> Vec<u16> {
    let mut units = text
        .iter_units(pos.saturating_sub(2)..pos)
        .expect("caret is in bounds")
        .collect::<Vec<_>>();
    if units.len() == 2 && code_point_at(&units, 0).is_some_and(|cp| code_point_size(cp) == 1) {
        units.remove(0);
    }
    units
}

fn cursor(pos: usize) -> SelectionRange {
    EditorSelection::cursor(pos, None, None, None)
}

fn surround(
    state: &EditorState,
    range: SelectionRange,
    open: &[u16],
    close: &[u16],
) -> Result<RangeEdit, EditError> {
    let start = range.from();
    let end = range.to();
    edit(
        state,
        [(start..start, open), (end..end, close)],
        EditorSelection::range(
            range.anchor() + open.len(),
            range.head() + open.len(),
            None,
            None,
            None,
        ),
        Some(end + open.len()),
    )
}

fn pair(
    state: &EditorState,
    pos: usize,
    open: &[u16],
    close: &[u16],
) -> Result<RangeEdit, EditError> {
    let head = pos + open.len();
    edit(
        state,
        [(pos..pos, [open, close].concat().as_slice())],
        cursor(head),
        Some(head),
    )
}

fn skip(state: &EditorState, pos: usize, close: &[u16]) -> Result<RangeEdit, EditError> {
    let end = pos + close.len();
    // Keep the same-text replacement. Its mapping can consume the mark.
    edit(state, [(pos..end, close)], cursor(end), None)
}

fn edit<const N: usize>(
    state: &EditorState,
    changes: [(Range<usize>, &[u16]); N],
    selection: SelectionRange,
    mark: Option<usize>,
) -> Result<RangeEdit, EditError> {
    Ok(RangeEdit {
        changes: state.changes(&changes.map(|(range, units)| ChangeSpec {
            range,
            insert: TextInput::Units(units),
        }))?,
        selection,
        effects: mark.map(tracking::mark).into_iter().collect(),
    })
}

fn edit_all<'a>(
    state: &'a EditorState,
    event: &str,
    annotations: &[Annotation],
    mut plan: impl FnMut(SelectionRange) -> Result<Option<RangeEdit>, EditError>,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let mut edits = Vec::new();
    for &range in state.selection().ranges() {
        let Some(edit) = plan(range)? else {
            return Ok(None);
        };
        edits.push(edit);
    }
    let mut edits = edits.into_iter();
    let mut plan = state
        .change_by_range(|_| Ok(edits.next().expect("one edit per range")))?
        .into_plan();
    plan.scroll_into_view = true;
    state
        .prepare_transaction(&[TransactionSpec {
            user_event: Some(event),
            annotations,
            ..plan.as_spec()
        }])
        .map(Some)
}
