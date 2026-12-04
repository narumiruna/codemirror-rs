//! Drop cursor state for host-routed drag events in UTF-16 units.

use std::sync::LazyLock;

use codemirror_state::{
    Assoc, ConfigurationError, EditError, MapMode,
    utf16::{EditorState, Extension, StateEffect, StateEffectType, StateField},
};

use super::selection_layers::{LayerRect, RectangleMarker};

/// Set or clear the cursor in the transaction's result coordinates. Map it
/// to the preceding side when another change inserts text at that offset.
pub static SET_DROP_CURSOR: LazyLock<StateEffectType<Option<usize>>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|position: &Option<usize>, changes| match *position {
        Some(pos) => changes
            .map_pos(pos, Assoc::Before, MapMode::Simple)
            .map(Some),
        None => Some(None),
    })
});

static DROP_CURSOR: LazyLock<StateField<Option<usize>>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(None),
        |position: &Option<usize>, update| {
            let mut next = position.and_then(|pos| {
                update
                    .changes()
                    .map_pos(pos, Assoc::Before, MapMode::Simple)
            });
            for effect in &update.transaction().effects {
                if let Some(value) = effect.get(&SET_DROP_CURSOR) {
                    next = *value;
                }
            }
            if next.is_some_and(|pos| pos > update.state().text().len()) {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(next)
        },
    )
});

/// Track the host's drag target. This does not install drag listeners or
/// accept a drop. On drag-over, use [`set_drop_cursor`] with the hit test
/// result; on a drop, drag end, or exit, pass `None`.
pub fn drop_cursor() -> Extension {
    Extension::from(&*DROP_CURSOR)
}

/// The current target, including a position inside a surrogate pair.
pub fn drop_cursor_position(state: &EditorState) -> Option<usize> {
    state
        .context()
        .field(&DROP_CURSOR)
        .expect("valid drop cursor field")
        .and_then(|position| *position)
}

/// Request an effect only if tracking is installed and the target changed.
pub fn set_drop_cursor(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<StateEffect>, EditError> {
    let Some(previous) = state.context().field(&DROP_CURSOR)? else {
        return Ok(None);
    };
    if position.is_some_and(|pos| pos > state.text().len()) {
        return Err(EditError::InvalidRange);
    }
    Ok((*previous != position).then(|| SET_DROP_CURSOR.of(position)))
}

/// Project the target using a caret rectangle in the host's overlay
/// coordinates. A missing measurement hides the marker without clearing it.
pub fn drop_cursor_marker(
    state: &EditorState,
    measure: impl FnOnce(usize) -> Option<LayerRect>,
) -> Option<RectangleMarker> {
    let rect = measure(drop_cursor_position(state)?)?;
    Some(RectangleMarker::measured("cm-dropCursor", rect, false))
}
