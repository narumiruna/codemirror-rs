//! Insert and navigate snippets in a lossless UTF-16 editor.
//!
//! Use the shared [`Snippet`] parser for UTF-8 templates. All document
//! positions are UTF-16 code units. Insertion installs a tracking field on
//! demand when the template has more than one stop. Apply the returned plans
//! to their starting state and honor their scroll requests. The session ends
//! when an edit deletes a field boundary, an explicit selection leaves the
//! active field, or navigation reaches the final stop.
//!
//! The host binds keys, draws field ranges, and routes typing through the
//! selected ranges. Enable multiple selections to edit linked occurrences
//! together. A change at only one occurrence does not mirror to the others.
//! This module does not apply completion picks or handle pointer events.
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
    Assoc, ConfigurationError, EditError, MapMode,
    utf16::{
        Change, ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, SelectionRange,
        StateEffectType, StateField, Text, TransactionChanges, TransactionPlan, TransactionSpec,
    },
};

use super::{Snippet, js_whitespace};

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
    mut range: Range<usize>,
    indent_unit: &[u16],
) -> Result<TransactionPlan, EditError> {
    let length = state.text().len();
    if range.start > range.end || range.end > length {
        return Err(EditError::InvalidRange);
    }
    let main = state.selection().main();
    if range.end == main.from() {
        range.end = main.to();
    }
    let mut offset = range.start;
    let mut lines = Vec::with_capacity(snippet.lines.len());
    let mut sites = Vec::new();
    let base = if snippet.lines.len() > 1 {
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
    for (index, line) in snippet.lines.iter().enumerate() {
        let mut rendered = Vec::new();
        let tabs = if index == 0 {
            0
        } else {
            let tabs = line.text.bytes().take_while(|&byte| byte == b'\t').count();
            rendered.extend_from_slice(&base);
            for _ in 0..tabs {
                rendered.extend_from_slice(indent_unit);
            }
            tabs
        };
        let indent_end = offset
            .checked_add(rendered.len())
            .ok_or(EditError::LengthOverflow)?;
        rendered.extend(line.text[tabs..].encode_utf16());
        let (mut byte, mut unit) = (0, 0);
        for (field, site) in &line.fields {
            unit += line.text[byte..site.start].encode_utf16().count();
            let start = unit;
            unit += line.text[site.clone()].encode_utf16().count();
            byte = site.end;
            let position = |unit| {
                // Shift template positions by the indentation width minus the removed tabs.
                indent_end
                    .checked_add(unit)
                    .ok_or(EditError::LengthOverflow)?
                    .checked_sub(tabs)
                    .ok_or(EditError::InvalidSelection)
            };
            sites.push((*field, position(start)?..position(unit)?));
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
            effects.push(Extension::from(&*TRACKED).append());
        }
    }
    state.resolve_transaction(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&changes)),
        selection: selection.as_ref(),
        scroll_into_view: true,
        effects: &effects,
        ..TransactionSpec::default()
    }])
}

/// Select the next field. Selecting the last field also ends the session.
pub fn next_snippet_field(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    move_field(state, |active| Some(active + 1))
}

/// Select the previous field, or decline at the first field.
pub fn previous_snippet_field(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    move_field(state, |active| active.checked_sub(1))
}

fn move_field(
    state: &EditorState,
    field: impl FnOnce(usize) -> Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    let Some(session) = active_snippet(state)? else {
        return Ok(None);
    };
    let Some(active) = field(session.active) else {
        return Ok(None);
    };
    let selection = session.selection(active)?;
    let next = (active + 1 < session.stops).then(|| {
        Arc::new(SnippetSession {
            active,
            ..(*session).clone()
        })
    });
    Ok(Some(state.resolve_transaction(&[TransactionSpec {
        selection: Some(&selection),
        effects: &[SET_ACTIVE.of(next)],
        scroll_into_view: true,
        ..TransactionSpec::default()
    }])?))
}

/// End the session without changing text or selection.
pub fn clear_snippet(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    if active_snippet(state)?.is_none() {
        return Ok(None);
    }
    Ok(Some(state.resolve_transaction(&[TransactionSpec {
        effects: &[SET_ACTIVE.of(None)],
        ..TransactionSpec::default()
    }])?))
}
