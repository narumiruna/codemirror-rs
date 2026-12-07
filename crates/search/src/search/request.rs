use std::sync::{Arc, LazyLock};

use crate::{
    ConfigurationError, EditorState, Extension, Facet, SelectionRange, StateEffect, StateField,
    view::{EditorView, SCROLL_INTO_VIEW, ScrollTarget, Viewport},
};

/// Read-only properties of the requesting byte view. History metadata is not
/// part of the search configuration, so one callback can serve different views.
pub trait SearchView {
    fn focused(&self) -> bool;
    fn viewport(&self) -> &Viewport;
}

impl<M: Clone> SearchView for EditorView<M> {
    fn focused(&self) -> bool {
        self.focused()
    }

    fn viewport(&self) -> &Viewport {
        self.viewport()
    }
}

/// Pass the editor view to a mounted command. A headless state has no view;
/// it does not report a fabricated focus or viewport.
pub trait SearchTarget {
    fn state(&self) -> &EditorState;
    fn view(&self) -> Option<&dyn SearchView>;
}

impl SearchTarget for EditorState {
    fn state(&self) -> &EditorState {
        self
    }

    fn view(&self) -> Option<&dyn SearchView> {
        None
    }
}

impl<M: Clone> SearchTarget for EditorView<M> {
    fn state(&self) -> &EditorState {
        self.state()
    }

    fn view(&self) -> Option<&dyn SearchView> {
        Some(self)
    }
}

type MatchScroll = Arc<dyn Fn(SelectionRange, &dyn SearchTarget) -> StateEffect + Send + Sync>;
type Config = Result<Option<MatchScroll>, ConfigurationError>;
static CALLBACKS: LazyLock<Facet<MatchScroll, Config>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&MatchScroll]| match inputs.split_first() {
        None => Ok(None),
        Some((first, rest)) if rest.iter().all(|other| Arc::ptr_eq(first, other)) => {
            Ok(Some((*first).clone()))
        }
        Some(_) => Err(ConfigurationError::InvalidFieldData),
    })
});
static MATCH_SCROLL: LazyLock<StateField<Option<MatchScroll>>> = LazyLock::new(|| {
    StateField::new(
        |state| (*state.facet(&CALLBACKS)?).clone(),
        |_, update| (*update.state().facet(&CALLBACKS)?).clone(),
    )
});

/// Override the reveal effect of Find Next, Find Previous and Replace Next.
/// This installs query state. Distinct callbacks conflict; clone the
/// extension to reuse one callback. Without an override the commands emit
/// [`SCROLL_INTO_VIEW`] with the whole proposed selection.
///
/// The callback runs once per selected match, before transaction filters. The
/// range uses post-change UTF-8 bytes. The target supplies the starting state
/// and the requesting view, or no view for a headless command. The returned
/// effect follows announcements and undergoes normal filtering and mapping.
pub fn scroll_to_match(
    callback: impl Fn(SelectionRange, &dyn SearchTarget) -> StateEffect + Send + Sync + 'static,
) -> Extension {
    Extension::group([
        CALLBACKS.of(Arc::new(callback)),
        MATCH_SCROLL.extension(),
        super::query_state::search_installation(),
    ])
}

pub(super) fn match_scroll_effect(target: &dyn SearchTarget, range: SelectionRange) -> StateEffect {
    let config = target
        .state()
        .context()
        .field(&MATCH_SCROLL)
        .expect("valid scroll callback");
    match config.as_deref().and_then(Option::as_ref) {
        Some(effect) => effect(range, target),
        None => SCROLL_INTO_VIEW.of(ScrollTarget::new(range)),
    }
}
