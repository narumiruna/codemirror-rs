//! Drive the installed Lezer worker from real GPUI frame and idle callbacks.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_rs::{
    language::lezer_grammar::{LezerUnitClockScheduler, LezerUnitIdleClock, lezer_syntax_utf16},
    language_data::lezer_extension_utf16,
    utf16::{
        EditorSelection, EditorState, TextInput,
        view::{EditorView, Viewport},
    },
};
use gpui::{
    App, Context, IntoElement, Render, ScrollHandle, Window, WindowOptions, div, prelude::*, px,
};
use serde_json::json;

struct Grammar {
    scroll: ScrollHandle,
    view: EditorView,
}

impl Grammar {
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = "@top Main { Rule }\n".to_string()
            + &"Rule { @digit+ }\n".repeat(645)
            + "Tail { \"x\" }";
        let units: Vec<_> = source.encode_utf16().collect();
        let initial = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            lezer_extension_utf16(),
        )
        .unwrap();
        let before = lezer_syntax_utf16(&initial).unwrap().unwrap();
        assert!(!before.complete());
        let view = EditorView::new(initial.clone());
        cx.spawn_in(win, async move |weak, cx| {
            let start = Instant::now();
            let worker = LezerUnitClockScheduler::view_worker();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let finished = weak
                    .update_in(cx, |s, _, cx| {
                        if s.scroll.bounds_for_item(0).is_none() {
                            return false;
                        }
                        let text = s.view.state().text();
                        let from = text.line(s.scroll.top_item() + 1).unwrap().range.start;
                        let to = text.line(s.scroll.bottom_item() + 1).unwrap().range.end;
                        let measured = Viewport::new(text, from..to, [from..to]).unwrap();
                        if s.view.viewport() != &measured {
                            s.view.set_viewport(measured).unwrap();
                        }
                        if let Some(wake) = worker.pending(&s.view).unwrap() {
                            worker
                                .run(
                                    &mut s.view,
                                    &wake,
                                    usize::MAX,
                                    LezerUnitIdleClock {
                                        now_ms: &mut || start.elapsed().as_millis() as u64,
                                        time_remaining_ms: None,
                                        input_pending: None,
                                    },
                                )
                                .unwrap();
                        }
                        let tree = lezer_syntax_utf16(s.view.state()).unwrap().unwrap();
                        cx.notify();
                        if !tree.complete() {
                            return false;
                        }
                        assert!(worker.pending(&s.view).unwrap().is_none());
                        assert!(Arc::ptr_eq(
                            &before,
                            &lezer_syntax_utf16(&initial).unwrap().unwrap()
                        ));
                        let mut pending = vec![tree.tree().root()];
                        let mut hash = 2166136261u32;
                        let mut count = 0;
                        while let Some(node) = pending.pop() {
                            count += 1;
                            for n in [
                                u32::from(node.term()),
                                node.range().start as u32,
                                node.range().end as u32,
                            ] {
                                hash = (hash ^ n).wrapping_mul(16777619);
                            }
                            pending.extend(node.children().rev());
                        }
                        println!(
                            "standalone={}",
                            json!([
                                tree.parsed_to(),
                                tree.tree().root().range().end,
                                count,
                                hash
                            ])
                        );
                        cx.quit();
                        true
                    })
                    .unwrap();
                if finished {
                    break;
                }
            }
        })
        .detach();
        Self {
            view,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Render for Grammar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let source = String::from_utf16(&self.view.state().text().to_units()).unwrap();
        div()
            .id("grammar")
            .w(px(500.))
            .h(px(100.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(
                source
                    .lines()
                    .map(|line| div().h(px(20.)).child(line.to_owned())),
            )
    }
}

fn main() {
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Grammar::new(win, cx))
            })
            .unwrap();
        },
    );
}
