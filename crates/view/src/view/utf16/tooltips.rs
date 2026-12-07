//! Host-measured direct and hover tooltips in UTF-16 states.

use std::sync::{Arc, LazyLock};

use codemirror_state::utf16::{
    EditorState, Extension, Facet, StateEffect, StateEffectType, StateField, StateFieldOptions,
};

pub use crate::view::tooltips::{
    ActiveTooltip, HoverSide, HoverSourceId, HoverTarget, Tooltip, TooltipConfig, TooltipGeometry,
    TooltipId, TooltipMeasurement, TooltipParentId, TooltipPlacement, TooltipPoint,
    TooltipPosition, TooltipPositions, TooltipRect,
};
use crate::view::tooltips::{
    Installation, TooltipLayout as Layout, TooltipSettings, collect_tooltips,
};

mod hover;

pub use hover::{
    HoverActive, HoverHide, HoverOptions, HoverPointer, HoverRequest, HoverSession, HoverTooltip,
    HoverUntil, close_hover_tooltips, has_hover_tooltips, hover_tooltip, hover_tooltip_with_time,
};

type Settings = TooltipSettings<EditorState>;
static CONFIG: LazyLock<Facet<Settings, Settings>> =
    LazyLock::new(|| Facet::new(TooltipSettings::combine));

static INSTALLATION: LazyLock<StateField<Installation>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| Ok(Installation::new(state.facet(&SHOW_TOOLTIP)?, None)),
        |previous, update| {
            Ok(Installation::update(
                previous,
                update.state().facet(&SHOW_TOOLTIP)?,
            ))
        },
        StateFieldOptions::default(),
    )
});

/// Direct tooltip inputs in precedence order. Positions are exact UTF-16
/// units, including surrogate interiors. Constant inputs are not mapped by
/// edits. Use a computed input to supply a changing anchor.
/// A missing box does not remove the layout while a provider is installed.
pub static SHOW_TOOLTIP: LazyLock<Facet<Option<Tooltip>, Vec<Option<Tooltip>>>> =
    LazyLock::new(|| {
        Facet::collect_with(|options| {
            options.enables(|_| {
                Extension::group([
                    Extension::from(&*INSTALLATION),
                    crate::view::stock_paint::BasePaint::Tooltip.extension_utf16(),
                ])
            });
        })
    });

pub fn active_tooltips(state: &EditorState) -> Vec<ActiveTooltip> {
    let tips = state.facet(&SHOW_TOOLTIP).expect("valid tooltip list");
    collect_tooltips(&tips, |id| {
        (id == TooltipId::HOVER_HOST)
            .then(|| state.facet(&hover::SECTIONS).expect("valid hover sections"))
    })
}

/// Look up the active tooltip data by identity. This does not create a widget.
pub fn get_tooltip(state: &EditorState, id: TooltipId) -> Option<ActiveTooltip> {
    active_tooltips(state)
        .into_iter()
        .find(|active| active.tooltip.id() == id)
}

/// Configure direct tooltip geometry. The first defined value per option wins.
pub fn tooltips(config: TooltipConfig) -> Extension {
    CONFIG.of(TooltipSettings {
        config,
        measure_space: None,
    })
}

/// Resolve the space during measurement. A higher-priority fixed or measured
/// space takes precedence. The callback receives the current lossless state.
pub fn tooltip_space(
    measure: impl Fn(&EditorState, &TooltipGeometry) -> TooltipRect + Send + Sync + 'static,
) -> Extension {
    CONFIG.of(TooltipSettings {
        config: TooltipConfig::default(),
        measure_space: Some(Arc::new(measure)),
    })
}

/// Return the fixed options without a geometry callback.
pub fn tooltip_config(state: &EditorState) -> TooltipConfig {
    state.facet(&CONFIG).expect("valid tooltip config").config
}

/// A request for the host to measure again after adopting a transaction.
pub static REPOSITION_TOOLTIPS: LazyLock<StateEffectType<()>> = LazyLock::new(StateEffectType::new);

pub fn reposition_tooltips() -> StateEffect {
    REPOSITION_TOOLTIPS.of(())
}

/// Retain placement and box lifetime between measurements of one view.
/// Supply current anchor rectangles and box sizes. The host renders and
/// schedules measures. Use a fresh layout when replacing the view or state.
/// This layout does not run hover sources or handle pointer events.
#[derive(Default)]
pub struct TooltipLayout(Layout);

impl TooltipLayout {
    pub fn position(
        &mut self,
        state: &EditorState,
        geometry: TooltipGeometry,
        measure: impl FnMut(&ActiveTooltip) -> TooltipMeasurement,
    ) -> TooltipPositions {
        let installation = state
            .context()
            .field(&INSTALLATION)
            .expect("valid tooltip installation");
        let settings = state.facet(&CONFIG).expect("valid tooltip config");
        self.0.position_from(
            installation.as_deref(),
            active_tooltips(state),
            settings.config,
            geometry,
            |geometry| {
                settings
                    .measure_space
                    .as_ref()
                    .map(|measure| measure(state, geometry))
            },
            measure,
        )
    }
}
