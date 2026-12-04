use std::sync::LazyLock;

use codemirror_state::utf16::{EditorState, Extension};

use crate::view::{
    ViewException,
    keymap::{KeyEvent, KeyModifiers},
};

use super::{
    EditorView, ViewPlugin, ViewPluginType,
    events::HostEvent,
    rectangle::{CrosshairCursor, CrosshairModifier, crosshair_cursor},
};

/// Modifier data for a routed `keydown`, `keyup`, or `mousemove` event.
/// For a modifier key event, identify that key even if its flag is not set.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CrosshairInput {
    pub key: Option<CrosshairModifier>,
    pub modifiers: KeyModifiers,
}

static PREFERENCES: [CrosshairModifier; 4] = [
    CrosshairModifier::Alt,
    CrosshairModifier::Control,
    CrosshairModifier::Shift,
    CrosshairModifier::Meta,
];
static PLUGINS: LazyLock<[ViewPluginType<(), CrosshairCursor>; 4]> = LazyLock::new(|| {
    PREFERENCES.map(|modifier| ViewPluginType::define(move |_, &()| Ok(crosshair_cursor(modifier))))
});
static ENABLE: LazyLock<[Extension; 4]> =
    LazyLock::new(|| std::array::from_fn(|i| PLUGINS[i].of(())));

/// Install a crosshair observer for the given modifier. Route keyboard and
/// pointer events with a [`CrosshairInput`] payload. These observations do not
/// consume events or create transactions. The host applies the cursor.
pub fn crosshair_cursor_extension(modifier: CrosshairModifier) -> Extension {
    let index = PREFERENCES
        .iter()
        .position(|&value| value == modifier)
        .unwrap();
    ENABLE[index].clone()
}

/// Whether any installed crosshair requests the pointer cursor now.
pub fn crosshair_cursor_active(view: &EditorView) -> bool {
    PLUGINS
        .iter()
        .any(|plugin| view.plugin(plugin).is_some_and(|cursor| cursor.is_down()))
}

impl ViewPlugin for CrosshairCursor {
    fn observe_host_event(
        &mut self,
        _: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        let Some(&input) = event.data::<CrosshairInput>() else {
            return Ok(());
        };
        let key = || {
            KeyEvent::new(
                input.key.map_or("", CrosshairModifier::name),
                input.modifiers,
            )
        };
        match event.name() {
            "keydown" => {
                self.key_down(key());
            }
            "keyup" => {
                self.key_up(key());
            }
            "mousemove" => {
                self.pointer_move(input.modifiers);
            }
            _ => (),
        }
        Ok(())
    }
}
