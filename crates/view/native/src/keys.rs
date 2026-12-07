use super::NativeEditor;
pub use codemirror_view::view::utf16::keymap::NativeCommand;
use codemirror_view::view::utf16::keymap::{KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform};
use gpui::{Context, KeyDownEvent, Window};
use std::time::Instant;

pub(crate) struct Keys {
    pub dispatcher: KeyDispatcher<NativeCommand>,
    clock: Instant,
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
            dispatcher: KeyDispatcher::new(platform),
            clock: Instant::now(),
        }
    }
}
impl NativeEditor {
    pub(crate) fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let name = match k.key.as_str() {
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
            key => key,
        };
        let m = k.modifiers;
        let event = KeyEvent::new(
            name,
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
        if let Ok(result) =
            self.keys
                .dispatcher
                .dispatch(&self.view.state().clone(), "editor", event, now, |cmd| {
                    cmd.run(&mut self.view)
                })
        {
            if result.handled {
                w.prevent_default();
                cx.notify();
            }
            if result.stop_propagation {
                cx.stop_propagation();
            }
        }
    }
}
