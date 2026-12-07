//! Scroll overrides for unit-coordinate Find and Replace commands.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    ConfigurationError,
    utf16::{
        EditorState, Extension, Facet, SelectionRange, StateEffect, StateField, StateFieldOptions,
    },
};
use codemirror_view::view::utf16::EditorView;
pub use codemirror_view::view::utf16::{
    SCROLL_INTO_VIEW as MATCH_REVEAL, ScrollTarget as MatchReveal,
};

/// The starting state and, for mounted commands, the actual requesting view.
pub trait SearchTarget {
    fn state(&self) -> &EditorState;
    fn view(&self) -> Option<&EditorView>;
}

impl SearchTarget for EditorState {
    fn state(&self) -> &EditorState {
        self
    }

    fn view(&self) -> Option<&EditorView> {
        None
    }
}

impl SearchTarget for EditorView {
    fn state(&self) -> &EditorState {
        self.state()
    }

    fn view(&self) -> Option<&EditorView> {
        Some(self)
    }
}

type MatchScroll = Arc<dyn Fn(SelectionRange, &dyn SearchTarget) -> StateEffect + Send + Sync>;
type ScrollConfig = Result<Option<MatchScroll>, ConfigurationError>;

static MATCH_SCROLL: LazyLock<Facet<MatchScroll, ScrollConfig>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&MatchScroll]| {
        let Some((first, rest)) = inputs.split_first() else {
            return Ok(None);
        };
        if rest.iter().any(|other| !Arc::ptr_eq(first, other)) {
            return Err(ConfigurationError::InvalidFieldData);
        }
        Ok(Some((*first).clone()))
    })
});
static MATCH_CONFIG: LazyLock<StateField<Option<MatchScroll>>> = LazyLock::new(|| {
    StateField::define(
        |state| (*state.facet(&MATCH_SCROLL)?).clone(),
        |_, update| (*update.state().facet(&MATCH_SCROLL)?).clone(),
        StateFieldOptions::default(),
    )
});

/// Override the reveal request for Find Next, Find Previous, and Replace Next.
/// Distinct callbacks conflict. Reuse the extension to share a callback.
/// This also installs query state.
///
/// The callback runs once per selected match, before transaction filters. The
/// range uses post-edit units. `target.view()` borrows the requesting view,
/// or returns `None` for a headless command. Its state is the starting state.
/// The returned effect replaces the default reveal and follows announcements.
/// [`MATCH_REVEAL`] is the view's scroll effect, not a separate host protocol.
pub fn scroll_to_match(
    effect: impl Fn(SelectionRange, &dyn SearchTarget) -> StateEffect + Send + Sync + 'static,
) -> Extension {
    Extension::group([
        MATCH_SCROLL.of(Arc::new(effect)),
        (&*MATCH_CONFIG).into(),
        super::query_state::installation(),
    ])
}

pub(super) fn effect(target: &dyn SearchTarget, range: SelectionRange) -> StateEffect {
    let config = target
        .state()
        .field(&MATCH_CONFIG)
        .expect("valid match scroll config");
    if let Some(callback) = config.as_deref().and_then(Option::as_ref) {
        callback(range, target)
    } else {
        MATCH_REVEAL.of(MatchReveal::new(range))
    }
}
