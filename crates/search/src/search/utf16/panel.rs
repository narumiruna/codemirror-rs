//! Factory configuration for the shared lossless panel registry.

use std::sync::LazyLock;

use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Extension, Facet, StateContext},
};
use codemirror_view::view::utf16::{
    EditorView,
    panels::{Panel, PanelFactory, PanelId, PanelPlacement, get_panel, get_panel_mut},
};

use super::query_state::installation;

enum Setting {
    Factory(PanelFactory),
    Placement(PanelPlacement),
}

#[derive(Default)]
struct PanelConfig {
    factory: Option<PanelFactory>,
    placement: Option<PanelPlacement>,
}

type Config = Result<PanelConfig, ConfigurationError>;
static CONFIG: LazyLock<Facet<Setting, Config>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Setting]| {
        let mut config = PanelConfig::default();
        for input in inputs {
            let conflict = match input {
                Setting::Factory(factory) => config
                    .factory
                    .replace(factory.clone())
                    .is_some_and(|previous| previous.id() != factory.id()),
                Setting::Placement(side) => config
                    .placement
                    .replace(*side)
                    .is_some_and(|previous| previous != *side),
            };
            if conflict {
                return Err(ConfigurationError::InvalidFieldData);
            }
        }
        Ok(config)
    })
});

pub(super) fn validate(state: &StateContext<'_>) -> Result<(), ConfigurationError> {
    state
        .facet(&CONFIG)?
        .as_ref()
        .as_ref()
        .map(|_| ())
        .map_err(|error| *error)
}

/// The stock form belongs to its mounted view, not to cloned editor state.
/// Hosts draw the controls and route input to this instance.
pub struct StockSearchPanel(super::SearchPanelForm);

impl StockSearchPanel {
    pub fn form(&self) -> &super::SearchPanelForm {
        &self.0
    }
}

/// Edit the current stock form. A custom or closed panel has no stock fields.
pub fn stock_search_form_mut(view: &mut EditorView) -> Option<&mut super::SearchPanelForm> {
    Some(&mut get_panel_mut::<StockSearchPanel>(view, &SEARCH_PANEL)?.0)
}

impl Panel for StockSearchPanel {
    fn update(&mut self, update: &codemirror_view::view::utf16::ViewUpdate) {
        for step in update.transactions() {
            self.0.update(step.transaction());
        }
    }
    fn placement(&self, state: &EditorState) -> Option<PanelPlacement> {
        let config = state.facet(&CONFIG).expect("typed search panel config");
        Some(
            config
                .as_ref()
                .as_ref()
                .expect("validated search panel config")
                .placement
                .unwrap_or_default(),
        )
    }
}

static STOCK: LazyLock<PanelFactory> = LazyLock::new(|| {
    PanelFactory::new(PanelPlacement::Bottom, |state| {
        StockSearchPanel(
            super::SearchPanelForm::mount(state).expect("registered open Search panel"),
        )
    })
});

pub(super) static SEARCH_PANEL: LazyLock<PanelFactory> = LazyLock::new(|| {
    PanelFactory::select(|state| {
        let config = state.facet(&CONFIG).expect("typed search panel config");
        let config = config
            .as_ref()
            .as_ref()
            .expect("validated search panel config");
        config.factory.clone().unwrap_or_else(|| STOCK.clone())
    })
});

/// Install Search with a custom panel factory. Repeated inputs with the
/// same factory ID are allowed. Distinct factories conflict, even at
/// different precedence. The custom factory supplies its own side and
/// receives the accepted state when the view creates a panel. Changing the
/// factory does not replace an open instance.
pub fn search_panel_factory(factory: PanelFactory) -> Extension {
    Extension::group([CONFIG.of(Setting::Factory(factory)), installation()])
}

/// Install Search with an explicit stock panel side. With no setting the
/// stock panel opens at the bottom. Conflicting explicit sides are rejected.
/// The view reads the side when it creates or regroups a stock panel. It
/// does not replace a live instance. This option does not affect custom panels.
pub fn search_panel_placement(placement: PanelPlacement) -> Extension {
    Extension::group([CONFIG.of(Setting::Placement(placement)), installation()])
}

/// The Search panel's stable ID in the view's panel groups. Custom Search
/// instances use this ID, not the ID of their configured constructor.
pub fn search_panel_id() -> PanelId {
    SEARCH_PANEL.id()
}

/// Borrow the view's current Search panel. Return `None` if the panel is
/// closed or has a different type. The host owns drawing, input, and focus.
pub fn get_search_panel<P: Panel>(view: &EditorView) -> Option<&P> {
    get_panel(view, &SEARCH_PANEL)
}
