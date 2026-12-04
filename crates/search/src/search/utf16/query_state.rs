//! Stored queries and transaction plans to open and close Search.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        ChangeSet, EditorState, Extension, Facet, StateContext, StateEffect, StateEffectType,
        StateField, StateFieldOptions, TransactionPlan,
    },
};

use codemirror_view::view::utf16::panels::SHOW_PANEL;

use super::{SearchOptions, SearchPanelInput, SearchQuery, panel};

#[derive(Clone)]
struct SearchState {
    query: SearchQuery,
    panel_open: bool,
}

/// Optional defaults for a newly installed query field. Omitted options do
/// not take part in merging. Conflicting explicit settings are an error.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SearchConfig {
    pub case_sensitive: Option<bool>,
    pub whole_word: Option<bool>,
    pub regexp: Option<bool>,
    pub literal: Option<bool>,
}

impl From<SearchOptions> for SearchConfig {
    fn from(value: SearchOptions) -> Self {
        Self {
            case_sensitive: Some(value.case_sensitive),
            whole_word: Some(value.whole_word),
            regexp: Some(value.regexp),
            literal: Some(value.literal),
        }
    }
}

type Options = Result<SearchOptions, ConfigurationError>;
static OPTIONS: LazyLock<Facet<SearchConfig, Options>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&SearchConfig]| {
        let merge = |get: fn(&SearchConfig) -> Option<bool>| {
            let mut values = inputs.iter().filter_map(|input| get(input));
            let Some(first) = values.next() else {
                return Ok(false);
            };
            if values.any(|value| value != first) {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(first)
            }
        };
        Ok(SearchOptions {
            case_sensitive: merge(|input| input.case_sensitive)?,
            whole_word: merge(|input| input.whole_word)?,
            literal: merge(|input| input.literal)?,
            regexp: merge(|input| input.regexp)?,
        })
    })
});
pub(super) static SET_QUERY: LazyLock<StateEffectType<SearchQuery>> =
    LazyLock::new(StateEffectType::new);
static TOGGLE_PANEL: LazyLock<StateEffectType<bool>> = LazyLock::new(StateEffectType::new);
static SEARCH_STATE: LazyLock<StateField<SearchState>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| {
            panel::validate(state)?;
            Ok(Arc::new(SearchState {
                query: default_query(state, (*state.facet(&OPTIONS)?)?, None),
                panel_open: false,
            }))
        },
        |value, update| {
            (*update.state().facet(&OPTIONS)?)?;
            panel::validate(update.state())?;
            let mut next = None;
            for effect in &update.transaction().effects {
                if let Some(query) = effect.get(&SET_QUERY) {
                    next.get_or_insert_with(|| value.as_ref().clone()).query = query.clone();
                } else if let Some(open) = effect.get(&TOGGLE_PANEL) {
                    next.get_or_insert_with(|| value.as_ref().clone())
                        .panel_open = *open;
                }
            }
            Ok(next.map_or_else(|| value.clone(), Arc::new))
        },
        StateFieldOptions::<SearchState>::default().provide(|field| {
            SHOW_PANEL.from_field(field, |search| {
                search.panel_open.then(|| panel::SEARCH_PANEL.clone())
            })
        }),
    )
});

pub(super) fn installation() -> Extension {
    (&*SEARCH_STATE).into()
}

/// Install the query field with partial defaults or a full `SearchOptions`.
/// Its initial query derives from merged defaults and the selection at
/// installation. Appending the extension during an edit uses the starting
/// selection. Later changes to defaults do not alter an existing query.
pub fn extension(config: impl Into<SearchConfig>) -> Extension {
    Extension::group([OPTIONS.of(config.into()), installation()])
}

/// Change the stored query without opening the panel. The last query effect
/// wins. A state without the search field does not act on this effect.
pub fn set_search_query(query: SearchQuery) -> StateEffect {
    SET_QUERY.of(query)
}

/// Get the stored query. Without the field, derive one from the main
/// selection and default options. An empty selection or one longer than
/// 100 UTF-16 units yields an empty query. Render stored breaks using the
/// configured output separator before escaping LF in nonliteral queries.
pub fn get_search_query(state: &EditorState) -> SearchQuery {
    stored_query(state)
        .unwrap_or_else(|| default_query(&state.context(), SearchOptions::default(), None))
}

/// Whether the search field requests an open panel, independent of focus.
pub fn search_panel_open(state: &EditorState) -> bool {
    search_state(state).is_some_and(|search| search.panel_open)
}

/// Plan a panel open or refocus. If not already installed, append the search
/// field. Reuse the previous query if there is no eligible selection. With
/// an open but unfocused input, only replace the query if it can run.
/// The view creates the panel after accepting an open state. The host moves
/// focus. Planning alone does neither.
pub fn open_search_panel(
    state: &EditorState,
    input: SearchPanelInput,
) -> Result<Option<TransactionPlan>, EditError> {
    let effects = if let Some(search) = search_state(state) {
        if search.panel_open && input != SearchPanelInput::Unfocused {
            return Ok(None);
        }
        let query = default_query(
            &state.context(),
            search.query.options(),
            Some(&search.query),
        );
        if !search.panel_open {
            vec![TOGGLE_PANEL.of(true), set_search_query(query)]
        } else if query.is_valid() {
            vec![set_search_query(query)]
        } else {
            return Ok(None);
        }
    } else {
        vec![TOGGLE_PANEL.of(true), installation().append()]
    };
    effect_plan(state, effects).map(Some)
}

/// Close the panel without removing the query. The host restores focus if
/// the panel had it. Return no plan if the panel is already closed.
pub fn close_search_panel(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    search_panel_open(state)
        .then(|| effect_plan(state, vec![TOGGLE_PANEL.of(false)]))
        .transpose()
}

pub(super) fn effect_plan(
    state: &EditorState,
    effects: Vec<StateEffect>,
) -> Result<TransactionPlan, EditError> {
    Ok(TransactionPlan {
        effects,
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), [])?)
    })
}

pub(super) fn stored_query(state: &EditorState) -> Option<SearchQuery> {
    search_state(state).map(|search| search.query.clone())
}

fn search_state(state: &EditorState) -> Option<Arc<SearchState>> {
    state.field(&SEARCH_STATE).expect("valid search field")
}

fn default_query(
    state: &StateContext<'_>,
    options: SearchOptions,
    fallback: Option<&SearchQuery>,
) -> SearchQuery {
    let selection = state.selection().main();
    if selection.from() == selection.to() || selection.to() - selection.from() > 100 {
        return fallback
            .cloned()
            .unwrap_or_else(|| SearchQuery::from_input(&[], options));
    }
    let mut source = state
        .text()
        .slice_units(selection.from()..selection.to(), state.line_break())
        .expect("valid selection");
    if !options.literal && source.contains(&u16::from(b'\n')) {
        source = source
            .into_iter()
            .flat_map(|unit| {
                let pair = if unit == u16::from(b'\n') {
                    [Some(u16::from(b'\\')), Some(u16::from(b'n'))]
                } else {
                    [Some(unit), None]
                };
                pair.into_iter().flatten()
            })
            .collect();
    }
    SearchQuery::from_input(&source, options)
}
