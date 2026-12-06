use std::{sync::Arc, time::Instant};

use codemirror_rs::{
    language::markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
    language_data::NativeLanguage,
    setup::SetupEditor,
    view::keymap::{KeyEvent, KeyModifiers},
};
use gpui::{Context, FocusHandle, IntoElement, KeyDownEvent, Render, Window, div, prelude::*};

const SOURCE: &str = "> ```html\r\n> <script>\r\n>   const x = call(12);\r\n> </script>\r\n> ```";

pub struct ParentProbe {
    editor: SetupEditor<()>,
    focus: FocusHandle,
    started: Instant,
    press: usize,
}

impl ParentProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let extension = markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(|name| {
                    (name == "html").then_some(NativeLanguage::Html)
                }))),
                ..Default::default()
            },
        );
        let probe = Self {
            editor: super::editor(SOURCE, SOURCE.find("12").unwrap() + 1, extension),
            focus,
            started: Instant::now(),
            press: 0,
        };
        println!("parent=source {}", serde_json::to_string(SOURCE).unwrap());
        probe.report("initial", false);
        probe
    }

    fn report(&self, event: &str, done: bool) {
        let view = self.editor.view();
        let selection = view.state().selection().main();
        assert_eq!(view.state().text().as_str(), SOURCE);
        assert_eq!(view.undo_depth(), 0);
        println!(
            "parent={event} anchor={} head={} undirectional={} done={done}",
            selection.anchor(),
            selection.head(),
            selection.undirectional(),
        );
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "f12" {
            cx.quit();
            return;
        }
        if key.key != "i" || !key.modifiers.control {
            return;
        }
        let modifiers = KeyModifiers {
            alt: key.modifiers.alt,
            control: key.modifiers.control,
            meta: key.modifiers.platform,
            shift: key.modifiers.shift,
        };
        let before = self.editor.view().state().selection().clone();
        let result = self
            .editor
            .key_event_with(
                KeyEvent::new(&key.key, modifiers),
                self.started.elapsed(),
                (),
                Default::default(),
            )
            .unwrap();
        let done = &before != self.editor.view().state().selection();
        assert!(!done || result.key.handled);
        self.press += 1;
        self.report(&self.press.to_string(), done);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ParentProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(super::scene_marker())
            .children(SOURCE.lines().map(|line| div().child(line)))
    }
}
