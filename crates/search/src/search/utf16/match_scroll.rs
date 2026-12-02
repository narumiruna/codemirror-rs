//! Scroll overrides for unit-coordinate Find and Replace commands.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    Assoc, ConfigurationError,
    utf16::{
        EditorState, Extension, Facet, SelectionRange, StateEffect, StateEffectType, StateField,
        StateFieldOptions,
    },
};

use crate::view::ScrollStrategy;

type MatchScroll = Arc<dyn Fn(SelectionRange, &EditorState) -> StateEffect + Send + Sync>;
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

/// Override the reveal request for Find Next, Find Previous, and Replace Next,
/// for both literal and regex queries. This does not install query state.
/// Distinct callbacks conflict even at different precedences. Clone the
/// returned extension to install the same callback in more than one group.
///
/// The callback runs once if the command selects a match. It receives the
/// proposed selection in post-edit UTF-16 units and the starting state. Its
/// effect follows the announcements and goes through normal transaction
/// filtering and mapping. Return [`MATCH_REVEAL`] for a custom scroll target,
/// or another effect. An override suppresses the default selection reveal
/// even if a transaction filter later drops the effect.
pub fn scroll_to_match(
    effect: impl Fn(SelectionRange, &EditorState) -> StateEffect + Send + Sync + 'static,
) -> Extension {
    Extension::group([MATCH_SCROLL.of(Arc::new(effect)), (&*MATCH_CONFIG).into()])
}

pub(super) fn effect(state: &EditorState, range: SelectionRange) -> Option<StateEffect> {
    let callback = state
        .field(&MATCH_CONFIG)
        .expect("valid match scroll config")?;
    Some(callback.as_ref().as_ref()?(range, state))
}

/// Ask the host to reveal a UTF-16 range after accepting the transaction.
/// Margins use the host's layout units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchReveal {
    pub range: SelectionRange,
    pub x: ScrollStrategy,
    pub y: ScrollStrategy,
    pub x_margin: f64,
    pub y_margin: f64,
}

impl MatchReveal {
    /// Reveal a range only if necessary, with a margin of five on each axis.
    pub fn new(range: SelectionRange) -> Self {
        Self {
            range,
            x: ScrollStrategy::Nearest,
            y: ScrollStrategy::Nearest,
            x_margin: 5.0,
            y_margin: 5.0,
        }
    }
}

/// A range reveal effect for lossless Search. Map the range through edits
/// with before association for carets. Empty changes keep the target as is.
pub static MATCH_REVEAL: LazyLock<StateEffectType<MatchReveal>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|target: &MatchReveal, changes| {
        Some(if changes.is_empty() {
            *target
        } else {
            MatchReveal {
                range: target.range.map(changes, Assoc::Before).ok()?,
                ..*target
            }
        })
    })
});
