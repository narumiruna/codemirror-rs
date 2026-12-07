//! Insert and navigate snippets in a lossless UTF-16 editor.
//!
//! Parse a native template with [`Snippet::parse_utf16`] to keep every code
//! unit, including lone surrogates. Templates from [`Snippet::parse`] also work.
//! All document positions are UTF-16 code units. Insertion installs a tracking field on
//! demand when the template has more than one stop. Apply the returned plans
//! to their starting state and honor their scroll requests. The session ends
//! when an edit deletes a field boundary, an explicit selection leaves the
//! active field, or navigation reaches the final stop.
//!
//! The first multi-field insertion installs the default snippet bindings.
//! The host routes keys and typing, and draws field ranges. Enable multiple
//! selections to edit linked occurrences
//! together. A change at only one occurrence does not mirror to the others.
//! Use [`CompletionSession::accept_with_action`](crate::autocomplete::utf16::CompletionSession::accept_with_action)
//! to pick a ready-list row with a snippet action, or [`apply_snippet_completion`]
//! if the caller has already checked eligibility.
//!
//! ```
//! use codemirror_autocomplete::{Snippet, snippet::utf16};
//! use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};
//!
//! let state = EditorState::new_with_extensions(
//!     TextInput::Units(&[0xd800]), EditorSelection::single(1, 1), Default::default(),
//! )?;
//! let plan = utf16::insert_snippet(&state, &Snippet::parse("${1:ok}${0}"), 1..1, &[32, 32])?;
//! let state = plan.apply(&state)?.state;
//! let next = utf16::next_snippet_field(&state)?.unwrap().apply(&state)?.state;
//! assert_eq!(next.text().to_units(), [0xd800, 111, 107]);
//! assert_eq!(next.selection().main().head(), 3);
//! # Ok::<(), codemirror_state::EditError>(())
//! ```

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Annotation, Assoc, ConfigurationError, EditError, MapMode, Precedence, Transaction,
    utf16::{
        Change, ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, Facet,
        PreparedTransaction, SelectionRange, StateEffectType, StateField, Text, TransactionChanges,
        TransactionPlan, TransactionSpec,
    },
};

use codemirror_view::view::utf16::keymap::{KeyBinding, compute_keymap_input};

use super::{Snippet, js_whitespace};
use crate::autocomplete::utf16::{PickedCompletion, picked_completion};

mod template;

impl Snippet {
    /// Parse a native snippet template in UTF-16 code units. Literal text,
    /// field defaults, and field names preserve lone surrogates. Use this with
    /// [`insert_snippet`] or a [snippet completion action](crate::autocomplete::utf16::CompletionAction::Snippet).
    pub fn parse_utf16(template: &[u16]) -> Self {
        self::template::parse(template)
    }
}

type ActiveSnippet = Option<Arc<SnippetSession>>;

static SET_ACTIVE: LazyLock<StateEffectType<ActiveSnippet>> = LazyLock::new(|| {
    // A deleted boundary maps to a clear effect, not a dropped effect.
    StateEffectType::with_mapping(|active, changes| Some(map_active(active, changes)))
});

static TRACKED: LazyLock<StateField<ActiveSnippet>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(None),
        |active, update| {
            let plan = update.transaction();
            if let Some(next) = plan
                .effects
                .iter()
                .find_map(|effect| effect.get(&SET_ACTIVE))
            {
                return Ok(next.clone());
            }
            Ok(map_active(active, update.changes()).filter(|session| {
                plan.selection.as_ref().is_none_or(|selection| {
                    selection.ranges().iter().all(|selected| {
                        session.sites.iter().any(|(field, range)| {
                            *field == session.active
                                && range.start <= selected.from()
                                && selected.to() <= range.end
                        })
                    })
                })
            }))
        },
    )
});

fn map_active(active: &ActiveSnippet, changes: &ChangeDesc) -> ActiveSnippet {
    let session = active.as_ref()?;
    if changes.is_empty() {
        return Some(session.clone());
    }
    let sites = session
        .sites
        .iter()
        .map(|(field, range)| {
            let start = changes.map_pos(range.start, Assoc::Before, MapMode::TrackDel)?;
            let end = changes.map_pos(range.end, Assoc::After, MapMode::TrackDel)?;
            Some((*field, start..end))
        })
        .collect::<Option<Arc<[_]>>>()?;
    Some(Arc::new(SnippetSession {
        sites,
        ..(**session).clone()
    }))
}

/// A snapshot of the live snippet's fields. Offsets refer to its current document.
#[derive(Clone, Debug)]
pub struct SnippetSession {
    sites: Arc<[(usize, Range<usize>)]>,
    active: usize,
    stops: usize,
}

impl SnippetSession {
    /// Zero-based tab order index of the active field.
    pub fn active_field(&self) -> usize {
        self.active
    }

    /// Each occurrence's tab order index and unit range, in template order.
    /// An empty range is a position marker. Ranges include inactive fields.
    pub fn occurrences(&self) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
        self.sites.iter().cloned()
    }

    fn selection(&self, field: usize) -> Result<EditorSelection, EditError> {
        EditorSelection::new(
            self.occurrences()
                .filter(|(index, _)| *index == field)
                .map(|(_, range)| SelectionRange::new(range.start, range.end))
                .collect(),
            0,
        )
    }
}

/// Read the active snippet. Return `None` before insertion or after it ends.
pub fn active_snippet(
    state: &EditorState,
) -> Result<Option<Arc<SnippetSession>>, ConfigurationError> {
    Ok(state.field(&TRACKED)?.and_then(|value| (*value).clone()))
}

/// Resolve a snippet insertion without applying it. If `range.end` is the
/// start of the main selection, replace through its end. Inherit indentation
/// from the insertion line, and replace each subsequent line's leading tabs
/// with one `indent_unit` per tab. Only template breaks become stored breaks.
/// Like a direct edit, this does not check read-only state; the caller decides
/// when to insert. State transaction filters and extenders still run.
pub fn insert_snippet(
    state: &EditorState,
    snippet: &Snippet,
    range: Range<usize>,
    indent_unit: &[u16],
) -> Result<TransactionPlan, EditError> {
    prepare_snippet(state, snippet, range, indent_unit, &[]).map(PreparedTransaction::into_plan)
}

/// Prepare a snippet pick with the picked completion and `input.complete`
/// annotations available to transaction hooks. Decline on read-only states.
/// The caller chooses the action and checks any completion session eligibility.
pub fn apply_snippet_completion<'a>(
    state: &'a EditorState,
    snippet: &Snippet,
    range: Range<usize>,
    indent_unit: &[u16],
    item: &PickedCompletion,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    apply_snippet_completion_with_annotations(
        state,
        snippet,
        range,
        indent_unit,
        &Arc::new(item.clone()),
        &[],
    )
}

pub(in crate::autocomplete) fn apply_snippet_completion_with_annotations<'a>(
    state: &'a EditorState,
    snippet: &Snippet,
    range: Range<usize>,
    indent_unit: &[u16],
    item: &Arc<PickedCompletion>,
    annotations: &[Annotation],
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let mut metadata = vec![
        picked_completion().of_arc(item.clone()),
        Transaction::user_event_annotation().of("input.complete".to_owned()),
    ];
    metadata.extend_from_slice(annotations);
    prepare_snippet(state, snippet, range, indent_unit, &metadata).map(Some)
}

fn prepare_snippet<'a>(
    state: &'a EditorState,
    snippet: &Snippet,
    mut range: Range<usize>,
    indent_unit: &[u16],
    annotations: &[Annotation],
) -> Result<PreparedTransaction<'a>, EditError> {
    let length = state.text().len();
    if range.start > range.end || range.end > length {
        return Err(EditError::InvalidRange);
    }
    let main = state.selection().main();
    if range.end == main.from() {
        range.end = main.to();
    }
    let template_lines = template::unit_lines(snippet);
    let mut offset = range.start;
    let mut lines = Vec::with_capacity(template_lines.len());
    let mut sites = Vec::new();
    let base = if template_lines.len() > 1 {
        let line = state
            .text()
            .line_at(offset)
            .ok_or(EditError::InvalidRange)?;
        line.text
            .iter_units(0..line.text.len())?
            .take_while(|&unit| char::from_u32(unit.into()).is_some_and(js_whitespace))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    for (index, line) in template_lines.iter().enumerate() {
        let mut rendered = Vec::new();
        let tabs = if index == 0 {
            0
        } else {
            let tabs = line
                .text
                .iter()
                .take_while(|&&unit| unit == u16::from(b'\t'))
                .count();
            rendered.extend_from_slice(&base);
            for _ in 0..tabs {
                rendered.extend_from_slice(indent_unit);
            }
            tabs
        };
        let indent_end = offset
            .checked_add(rendered.len())
            .ok_or(EditError::LengthOverflow)?;
        rendered.extend_from_slice(&line.text[tabs..]);
        let position = |unit| {
            // Shift template positions by the indentation width minus the removed tabs.
            indent_end
                .checked_add_signed(unit - tabs as isize)
                .ok_or(EditError::InvalidSelection)
        };
        for (field, site) in &line.fields {
            sites.push((*field, position(site.start)?..position(site.end)?));
        }
        offset = offset
            .checked_add(rendered.len() + 1)
            .ok_or(EditError::LengthOverflow)?;
        lines.push(rendered);
    }
    let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    let changes = ChangeSet::of(length, [Change::new(range, Text::from_lines(&lines)?)])?;
    let session = SnippetSession {
        sites: sites.into(),
        active: 0,
        stops: snippet.stops,
    };
    let selection = (session.stops > 0)
        .then(|| session.selection(0))
        .transpose()?;
    let mut effects = Vec::new();
    if session.stops > 1 {
        effects.push(SET_ACTIVE.of(Some(Arc::new(session))));
        if state.field(&TRACKED)?.is_none() {
            effects.push(Extension::group([Extension::from(&*TRACKED), KEYS.clone()]).append());
        }
    }
    state.prepare_transaction(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&changes)),
        selection: selection.as_ref(),
        scroll_into_view: true,
        effects: &effects,
        annotations,
        ..TransactionSpec::default()
    }])
}

/// Commands installed on the first pick with more than one field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnippetCommand {
    Next,
    Previous,
    Clear,
}

type SnippetBindings = Arc<Vec<KeyBinding<SnippetCommand>>>;

/// Override the snippet bindings. The first group wins, including an empty
/// group. The default is Tab, Shift-Tab, and Escape. The keymap is registered
/// at highest precedence when the first multi-field snippet is inserted.
pub static SNIPPET_KEYMAP: LazyLock<Facet<SnippetBindings, SnippetBindings>> =
    LazyLock::new(|| {
        static DEFAULT: LazyLock<SnippetBindings> = LazyLock::new(|| {
            let mut tab = KeyBinding::new("Tab", SnippetCommand::Next);
            tab.shift = Some(SnippetCommand::Previous);
            Arc::new(vec![tab, KeyBinding::new("Escape", SnippetCommand::Clear)])
        });
        Facet::define(
            |groups: &[&SnippetBindings]| {
                groups
                    .first()
                    .map_or_else(|| DEFAULT.clone(), |group| (**group).clone())
            },
            |options| options.compare(Arc::ptr_eq),
        )
    });

static KEYS: LazyLock<Extension> = LazyLock::new(|| {
    compute_keymap_input(
        |deps| deps.facet(&SNIPPET_KEYMAP.reader()),
        |state| Ok((*state.facet(&SNIPPET_KEYMAP.reader())?).clone()),
    )
    .with_precedence(Precedence::Highest)
});

impl SnippetCommand {
    /// Prepare a navigation or clear command, with caller annotations present
    /// when transaction hooks run. Return `None` if the command cannot run.
    pub fn prepare<'a>(
        self,
        state: &'a EditorState,
        annotations: &[Annotation],
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        if self == Self::Clear {
            if active_snippet(state)?.is_none() {
                return Ok(None);
            }
            return state
                .prepare_transaction(&[TransactionSpec {
                    effects: &[SET_ACTIVE.of(None)],
                    annotations,
                    ..Default::default()
                }])
                .map(Some);
        }
        move_field(state, annotations, |session| match self {
            Self::Next => Some(session.active + 1),
            Self::Previous => session.active.checked_sub(1),
            Self::Clear => unreachable!(),
        })
    }
}

/// Select the next field. Selecting the last field also ends the session.
pub fn next_snippet_field(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    Ok(SnippetCommand::Next
        .prepare(state, &[])?
        .map(PreparedTransaction::into_plan))
}

/// Select the previous field, or decline at the first field.
pub fn previous_snippet_field(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    Ok(SnippetCommand::Previous
        .prepare(state, &[])?
        .map(PreparedTransaction::into_plan))
}

/// Whether the active snippet has a later field.
pub fn has_next_snippet_field(state: &EditorState) -> Result<bool, ConfigurationError> {
    Ok(active_snippet(state)?.is_some_and(|session| session.active + 1 < session.stops))
}

/// Whether the active snippet has an earlier field.
pub fn has_previous_snippet_field(state: &EditorState) -> Result<bool, ConfigurationError> {
    Ok(active_snippet(state)?.is_some_and(|session| session.active > 0))
}

/// Select all occurrences of the field at a host hit-test position. At a
/// shared edge, use the first occurrence in template order. A miss or a hit
/// in the active field declines so normal pointer handling can continue.
/// The final field ends the session. Coordinates count UTF-16 units.
pub fn select_snippet_field_at(
    state: &EditorState,
    position: usize,
) -> Result<Option<TransactionPlan>, EditError> {
    Ok(move_field(state, &[], |session| {
        session
            .sites
            .iter()
            .find(|(_, site)| site.start <= position && position <= site.end)
            .map(|(field, _)| *field)
            .filter(|&field| field != session.active)
    })?
    .map(PreparedTransaction::into_plan))
}

fn move_field<'a>(
    state: &'a EditorState,
    annotations: &[Annotation],
    field: impl FnOnce(&SnippetSession) -> Option<usize>,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let Some(session) = active_snippet(state)? else {
        return Ok(None);
    };
    let Some(active) = field(&session) else {
        return Ok(None);
    };
    let selection = session.selection(active)?;
    let next = (active + 1 < session.stops).then(|| {
        Arc::new(SnippetSession {
            active,
            ..(*session).clone()
        })
    });
    state
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&selection),
            effects: &[SET_ACTIVE.of(next)],
            scroll_into_view: true,
            annotations,
            ..TransactionSpec::default()
        }])
        .map(Some)
}

/// End the session without changing text or selection.
pub fn clear_snippet(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    Ok(SnippetCommand::Clear
        .prepare(state, &[])?
        .map(PreparedTransaction::into_plan))
}
