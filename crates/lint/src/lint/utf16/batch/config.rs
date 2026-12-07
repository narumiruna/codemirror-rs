//! Shared body lint configuration. The scheduler observes the same resolved
//! facet that supplies marker, hover, and panel settings. The gutter has its
//! own configuration and does not schedule lint scans.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    ConfigurationError,
    utf16::{Facet, StateContext},
};

use super::{
    Diagnostic,
    hover::{TooltipFilter, TooltipHide},
    providers::{LintConfig, LintSource},
};

/// A body marker filter in exact document units. Reuse its `Arc` when several
/// configurations contribute the same callback.
pub type MarkerFilter = dyn Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Result<Vec<Arc<Diagnostic>>, ConfigurationError>
    + Send
    + Sync;

#[derive(Clone)]
pub(super) enum Input {
    Linter(Option<LintSource>, LintConfig),
    MarkerFilter(Arc<MarkerFilter>),
    TooltipFilter(TooltipFilter),
    TooltipHide(TooltipHide),
    AutoPanel(bool),
}

impl Input {
    pub(super) fn linter(&self) -> Option<(&Option<LintSource>, &LintConfig)> {
        match self {
            Self::Linter(source, config) => Some((source, config)),
            _ => None,
        }
    }
}

pub(super) static CONFIG: LazyLock<Facet<Input, Vec<Input>>> = LazyLock::new(Facet::collect);

pub(super) fn auto_panel(state: &StateContext<'_>) -> Result<bool, ConfigurationError> {
    Ok(state
        .facet(&CONFIG)?
        .iter()
        .any(|input| matches!(input, Input::AutoPanel(true))))
}
