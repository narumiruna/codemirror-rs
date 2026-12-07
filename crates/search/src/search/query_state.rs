use std::sync::{Arc, LazyLock};

use super::{SearchConfig, SearchOptions, SearchQuery, config, panel};
use crate::{
    ConfigurationError, EditorState, Extension, Facet, LINE_SEPARATOR, StateContext, StateEffect,
    StateEffectType, StateField, StateFieldOptions, Transaction,
    line_projection::splits_crlf,
    view::panels::{Panel, PanelId, PanelPlacement, SHOW_PANEL},
};

type Options = Result<SearchOptions, ConfigurationError>;
static SEARCH_OPTIONS: LazyLock<Facet<SearchConfig, Options>> =
    LazyLock::new(|| Facet::new(config::options));
static PANEL_ID: LazyLock<PanelId> = LazyLock::new(PanelId::new);
type Placement = Result<PanelPlacement, ConfigurationError>;
static PLACEMENT: LazyLock<Facet<PanelPlacement, Placement>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&PanelPlacement]| config::merge(inputs.iter().map(|v| **v)))
});

/// Set the placement of the registered search panel. The default is bottom.
/// Conflicting explicit sides reject the configuration. The stock panel keeps its
/// identity when its declared placement changes. An open custom panel keeps
/// the placement it had when it opened.
pub fn search_panel_placement(placement: PanelPlacement) -> Extension {
    Extension::group([PLACEMENT.of(placement), search_installation()])
}

/// Identify the native search panel in the shared panel registry.
/// The host owns its controls, event routing, and focus.
pub fn search_panel_id() -> PanelId {
    *PANEL_ID
}

#[derive(Clone)]
struct SearchState {
    query: Arc<SearchQuery>,
    panel_open: bool,
    custom_placement: Option<PanelPlacement>,
}

static SEARCH_STATE: LazyLock<StateField<SearchState>> = LazyLock::new(|| {
    StateField::define(
        |state| {
            (*state.facet(&PLACEMENT)?)?;
            Ok(SearchState {
                query: Arc::new(default_query(
                    state,
                    (*state.facet(&SEARCH_OPTIONS)?)?,
                    None,
                )?),
                panel_open: false,
                custom_placement: None,
            })
        },
        |value, update| {
            (*update.state().facet(&SEARCH_OPTIONS)?)?;
            let placement = (*update.state().facet(&PLACEMENT)?)?;
            let mut next = value.clone();
            for effect in update.transaction().effects() {
                if let Some(query) = effect.get(&SET_QUERY) {
                    next.query = Arc::new(query.clone());
                } else if let Some(open) = effect.get(&TOGGLE_PANEL) {
                    next.panel_open = *open;
                }
            }
            if !next.panel_open {
                next.custom_placement = None;
            } else if !value.panel_open && panel::has_factory(update.state())? {
                next.custom_placement = Some(placement);
            }
            Ok(next)
        },
        StateFieldOptions::<SearchState>::default()
            .compare(|a, b| {
                a.panel_open == b.panel_open
                    && a.custom_placement == b.custom_placement
                    && Arc::ptr_eq(&a.query, &b.query)
            })
            .provide(|field| {
                Extension::group([
                    SHOW_PANEL.compute_with_dependencies(
                        |deps| {
                            deps.field(&field);
                            deps.facet(&PLACEMENT);
                        },
                        move |state| {
                            let Some(search) =
                                state.field(&field)?.filter(|search| search.panel_open)
                            else {
                                return Ok(None);
                            };
                            let placement = search.custom_placement.map_or_else(
                                || state.facet(&PLACEMENT).and_then(|value| *value),
                                Ok,
                            )?;
                            Ok(Some(Panel::Custom {
                                id: search_panel_id(),
                                placement,
                            }))
                        },
                    ),
                    panel::lifecycle(),
                ])
            }),
    )
});
static SET_QUERY: LazyLock<StateEffectType<SearchQuery>> = LazyLock::new(StateEffectType::new);
static TOGGLE_PANEL: LazyLock<StateEffectType<bool>> = LazyLock::new(StateEffectType::new);

pub(super) fn search_installation() -> Extension {
    Extension::group([
        SEARCH_STATE.extension(),
        codemirror_view::view::stock_paint::BasePaint::Find.extension(),
    ])
}

/// Install all four explicit defaults. Use [`extension_with_config`] to omit fields.
/// The initial query uses the main selection at installation. If appending the
/// extension in a transaction, the initial query uses the start state.
pub fn extension(options: SearchOptions) -> Extension {
    extension_with_config(options.into())
}

/// Install partial defaults. Equal explicit values agree; unequal ones conflict.
/// Reconfiguration preserves the stored query.
pub fn extension_with_config(config: SearchConfig) -> Extension {
    Extension::group([SEARCH_OPTIONS.of(config), search_installation()])
}

/// Get the stored query. Without the extension, derive it from the main
/// selection with default options. Empty selections and selections longer
/// than 100 UTF-16 units yield an empty query. With an explicit LF separator,
/// CR is content, even before LF: it counts toward the limit and stays in
/// the query. The same rule applies when installing or opening search.
pub fn get_search_query(state: &EditorState) -> SearchQuery {
    stored_query(state).map_or_else(
        || {
            default_query(&state.context(), SearchOptions::default(), None)
                .expect("valid line separator facet")
        },
        |query| (*query).clone(),
    )
}

/// Change the query in an editor with the search extension. The last query
/// effect in a transaction wins. Without the extension, the effect is ignored.
pub fn set_search_query(query: SearchQuery) -> StateEffect {
    SET_QUERY.of(query)
}

/// Status of the main input in an open search panel. The host supplies this
/// status. It has no effect when the panel is closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchPanelInput {
    Missing,
    Focused,
    Unfocused,
}

/// Whether the editor's search panel is open. This does not track focus.
pub fn search_panel_open(state: &EditorState) -> bool {
    search_state(state).is_some_and(|search| search.panel_open)
}

/// Prepare the state update to open or refocus the search panel. The host
/// owns the panel and moves focus. An already open panel may need no update.
pub fn open_search_panel(state: &EditorState, input: SearchPanelInput) -> Option<Transaction> {
    let mut effects = Vec::new();
    if let Some(search) = search_state(state) {
        if search.panel_open && input != SearchPanelInput::Unfocused {
            return None;
        }
        let query = default_query(
            &state.context(),
            search.query.options(),
            Some(&search.query),
        )
        .ok()?;
        if !search.panel_open {
            effects.push(TOGGLE_PANEL.of(true));
        } else if !query.is_valid() {
            return None;
        }
        effects.push(set_search_query(query));
    } else {
        effects.push(TOGGLE_PANEL.of(true));
        effects.push(Extension::append(search_installation()));
    }
    Some(Transaction::default().with_effects(effects))
}

/// Close an open panel without removing its query or extension.
pub fn close_search_panel(state: &EditorState) -> Option<Transaction> {
    search_panel_open(state).then(|| Transaction::default().with_effects([TOGGLE_PANEL.of(false)]))
}

pub(super) fn stored_query(state: &EditorState) -> Option<Arc<SearchQuery>> {
    search_state(state).map(|search| search.query.clone())
}

fn search_state(state: &EditorState) -> Option<Arc<SearchState>> {
    state
        .context()
        .field(&SEARCH_STATE)
        .expect("valid search field")
}

fn default_query(
    state: &StateContext<'_>,
    options: SearchOptions,
    fallback: Option<&SearchQuery>,
) -> Result<SearchQuery, ConfigurationError> {
    let range = state.selection().main().range();
    let raw = state.text().slice(range.clone()).expect("valid selection");
    let separator = state.facet(&LINE_SEPARATOR)?;
    let separator = separator.as_deref().filter(|s| !s.is_empty());
    let text = state.text();
    let stored = text.has_explicit_lines();
    // Preserve content CR when a raw snapshot is configured with explicit LF.
    let raw_lf = !stored && separator == Some("\n");
    let lines = if stored {
        super::SearchLines::Stored
    } else if raw_lf {
        super::SearchLines::ExplicitLf
    } else {
        super::SearchLines::Explicit
    };
    let within_limit =
        super::take_units(text, range.clone(), 100, lines, false) == (range.len(), 0);
    if raw.is_empty() || !within_limit {
        return Ok(fallback
            .cloned()
            .unwrap_or_else(|| SearchQuery::from_input("", options)));
    }
    let mut selected = if raw_lf {
        lines.project(text, range.clone()).text.into_owned()
    } else {
        state
            .text()
            .slice_with_line_separator(range.clone(), separator.unwrap_or("\n"))
            .expect("valid selection")
    };
    if !stored
        && separator.is_none()
        && selected.contains('\r')
        && !splits_crlf(state.text().as_str(), range.start)
        && !splits_crlf(state.text().as_str(), range.end)
    {
        selected = selected.replace('\r', "\n");
    }
    if !options.literal && selected.contains('\n') {
        selected = selected.replace('\n', "\\n");
    }
    Ok(SearchQuery::from_input(&selected, options))
}
