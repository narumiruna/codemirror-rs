use super::NativeEditor;
use codemirror_rs::utf16::command_keys::CommandKeyDispatcher;
pub use codemirror_view::view::utf16::keymap::NativeCommand;
use codemirror_view::view::utf16::{
    EditorView,
    keymap::{KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform, KeyResult},
};
use gpui::{Context, KeyDownEvent, Window};
use std::{
    borrow::Cow,
    time::{Duration, Instant, UNIX_EPOCH},
};

mod geometry;
#[cfg(test)]
mod tests;

pub(crate) struct Keys {
    dispatcher: CommandKeyDispatcher,
    composition_keys: KeyDispatcher<NativeCommand>,
    clock: Instant,
    // Use the same time base as text input transactions when grouping history.
    epoch: Duration,
}
impl Keys {
    pub fn new() -> Self {
        let platform = if cfg!(target_os = "macos") {
            KeyPlatform::Mac
        } else if cfg!(target_os = "windows") {
            KeyPlatform::Windows
        } else {
            KeyPlatform::Linux
        };
        Self {
            dispatcher: CommandKeyDispatcher::new(platform),
            composition_keys: KeyDispatcher::new(platform),
            clock: Instant::now(),
            epoch: UNIX_EPOCH.elapsed().unwrap_or_default(),
        }
    }
    pub fn clear_sequence(&mut self) {
        self.dispatcher.clear_sequence();
        self.composition_keys.clear_sequence();
    }

    fn dispatch(
        &mut self,
        view: &mut EditorView,
        frame: Option<&crate::layout::Frame>,
        event: KeyEvent<'_>,
        now: Duration,
        composing: bool,
        rows: Option<usize>,
    ) -> KeyResult {
        if composing {
            // Keep native handlers available to the IME. Do not edit the marked text with stock commands.
            return self
                .composition_keys
                .dispatch(&view.state().clone(), "editor", event, now, |cmd| {
                    cmd.run(view)
                })
                .unwrap_or_default();
        }
        geometry::dispatch(
            &mut self.dispatcher,
            view,
            frame,
            event,
            self.epoch + now,
            rows,
        )
    }
}

fn key_name(key: &str) -> Cow<'_, str> {
    if matches!(
        key.as_bytes(),
        [b'f', b'1'..=b'9'] | [b'f', b'1', b'0'..=b'9'] | [b'f', b'2', b'0'..=b'4']
    ) {
        return Cow::Owned(key.to_ascii_uppercase());
    }
    Cow::Borrowed(match key {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "space" => " ",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        _ => key,
    })
}

impl NativeEditor {
    pub(crate) fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let name = key_name(&k.key);
        let m = k.modifiers;
        let event = KeyEvent::new(
            &name,
            KeyModifiers {
                control: m.control,
                alt: m.alt,
                meta: m.platform,
                shift: m.shift,
            },
        );
        let now = self.keys.clock.elapsed();
        if self.intercepted(
            &mut codemirror_view::events::HostEvent::keydown(e, event, now, true, false),
            w,
        ) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let composing = self.marked_range().is_some();
        if let Some(overlay) = &mut self.overlay {
            let shared = overlay.routes_native_keys(&self.view, composing);
            let result = overlay.key(&mut self.view, event, composing);
            if result.stop_propagation {
                cx.stop_propagation();
            }
            if result.handled {
                w.prevent_default();
                cx.notify();
                return;
            }
            if shared {
                return;
            }
        }
        let rows = self
            .overlay
            .as_ref()
            .and_then(|o| o.completion_visible_rows());
        let result = self.keys.dispatch(
            &mut self.view,
            self.frame.as_ref(),
            event,
            now,
            composing,
            rows,
        );
        if result.handled {
            w.prevent_default();
            cx.notify();
        }
        if result.stop_propagation {
            cx.stop_propagation();
        }
    }
}
