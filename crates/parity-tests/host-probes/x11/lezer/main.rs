//! Replay a pre-wake edit in a mounted grammar. Use the GPUI frame and timer queues.
use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Assoc,
    language::markdown::{
        MarkdownUnitCodeParser, markdown_code_worker_utf16, markdown_syntax_utf16,
        markdown_utf16_with_code_language_resolver,
    },
    language_data::lezer_language,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
        commands::CommentTokens,
        view::{EditorView, Viewport},
    },
};
use gpui::{
    App, Context, IntoElement, Render, ScrollHandle, Window, WindowOptions, div, prelude::*, px,
};
use serde_json::{Value, json};

struct Fence {
    scroll: ScrollHandle,
    view: EditorView,
    initial: EditorState,
}

fn sample(state: &EditorState) -> Value {
    let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
    let text = String::from_utf16(&state.text().to_units()).unwrap();
    let services = ["R { x", "S { x"].map(|marker| {
        let at = text.rfind(marker).unwrap() + marker.len();
        let comments = state
            .language_data_at::<CommentTokens>("commentTokens", at, Assoc::Before)
            .unwrap();
        let variable = syntax
            .highlights(at - 1..at)
            .unwrap()
            .any(|s| s.tags.iter().any(|t| t.name() == "variableName"));
        [
            comments.first().and_then(|c| c.line.as_deref()) == Some(&[47, 47]),
            variable,
        ]
    });
    json!([syntax.parsed_to(), services])
}

impl Fence {
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = format!(
            "```lezer\n{}```\n\n```lezer\nS {{ x }}\n```",
            "R { x }\n".repeat(700)
        );
        let units: Vec<_> = text.encode_utf16().collect();
        let initial = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            markdown_utf16_with_code_language_resolver(
                Default::default(),
                Arc::new(|_| Some(MarkdownUnitCodeParser::Lezer(lezer_language().clone()))),
                None,
            ),
        )
        .unwrap();
        let view = EditorView::new(initial.clone());
        cx.spawn_in(win, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if weak.update_in(cx, |s, _, _| s.report_viewport()).unwrap() {
                    break;
                }
            }
            let worker = markdown_code_worker_utf16();
            let ticket = weak
                .update_in(cx, |s, _, cx| {
                    println!("lezer=initial {}", sample(s.view.state()));
                    let ticket = worker.pending(&s.view).unwrap().unwrap();
                    // The host has private unfinished work, but no new public services.
                    let step = worker.run(&mut s.view, &ticket, 1, ()).unwrap().unwrap();
                    assert!(!step.published);
                    s.view
                        .dispatch(&[TransactionSpec {
                            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                                range: 9..10,
                                insert: TextInput::Units(&[78, 101, 119]),
                            }])),
                            ..Default::default()
                        }])
                        .unwrap();
                    println!("lezer=edited {}", sample(s.view.state()));
                    cx.notify();
                    ticket
                })
                .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            weak.update_in(cx, |s, _, cx| {
                assert!(
                    worker
                        .run(&mut s.view, &ticket, 16_384, ())
                        .unwrap()
                        .is_none()
                );
                let current = worker.pending(&s.view).unwrap().unwrap();
                assert!(
                    worker
                        .run(&mut s.view, &current, 16_384, ())
                        .unwrap()
                        .unwrap()
                        .published
                );
                assert!(worker.pending(&s.view).unwrap().is_none());
                println!("lezer=eof {}", sample(s.view.state()));
                println!("lezer=retained {}", sample(&s.initial));
                cx.quit();
            })
            .unwrap();
        })
        .detach();
        Self {
            scroll: ScrollHandle::new(),
            view,
            initial,
        }
    }

    fn report_viewport(&mut self) -> bool {
        if self.scroll.bounds_for_item(0).is_none() {
            return false;
        }
        let text = self.view.state().text();
        let from = text.line(self.scroll.top_item() + 1).unwrap().range.start;
        let to = text.line(self.scroll.bottom_item() + 1).unwrap().range.end;
        assert!(from < to && to < 3000);
        self.view
            .set_viewport(Viewport::new(text, from..to, [from..to]).unwrap())
            .unwrap();
        true
    }
}

impl Render for Fence {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let source = String::from_utf16(&self.view.state().text().to_units()).unwrap();
        div()
            .child(format!(
                "Published grammar services: {}",
                sample(self.view.state())
            ))
            .child(
                div()
                    .id("fences")
                    .w(px(500.))
                    .h(px(100.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(
                        source
                            .lines()
                            .map(|line| div().h(px(20.)).child(line.to_owned())),
                    ),
            )
    }
}

fn main() {
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Fence::new(win, cx))
            })
            .unwrap();
        },
    );
}
