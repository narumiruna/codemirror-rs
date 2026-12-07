//! Compare a measured Markdown fence before and after a GPUI timer fires.
use codemirror_rs::{
    language::markdown::{
        MarkdownUnitCodeParser as Parser, markdown_code_worker_utf16, markdown_syntax_utf16,
        markdown_utf16_with_code_language_resolver,
    },
    language_data::{cpp_language, java_language, rust_language, wast_language, xml_language},
    utf16::{
        ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
        view::{EditorView, Viewport},
    },
};
use gpui::{App, Context, Render, ScrollHandle, Window, WindowOptions, div, prelude::*, px};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

struct Fence {
    pin: Value,
    view: EditorView,
    scroll: ScrollHandle,
}

impl Fence {
    fn check(&self, state: &EditorState, stage: usize) {
        let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
        let expected = &self.pin["stages"][stage];
        let [mount] = syntax.code_overlays() else {
            panic!("missing fence")
        };
        let ranges = mount.included_ranges();
        if expected.get("gapData").is_some() {
            use codemirror_rs::{Assoc, utf16::commands::CommentTokens};
            for (offset, key) in [
                (ranges[0].end + 1, "gapData"),
                (ranges[1].start + 2, "bodyData"),
            ] {
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", offset, Assoc::Before)
                    .unwrap();
                let lines: Vec<_> = comments
                    .iter()
                    .map(|c| c.line.as_deref().map(String::from_utf16_lossy))
                    .collect();
                assert_eq!(serde_json::json!(lines), expected[key]);
            }
        }
        if expected.get("bracket").is_some() {
            use codemirror_rs::{
                Assoc,
                utf16::language::{
                    BracketConfig, IndentContext, IndentOptions, foldable, get_indentation,
                    match_brackets,
                },
            };
            let at = expected["at"].as_u64().unwrap() as usize;
            let hit = match_brackets(state, at, Assoc::After, BracketConfig::default())
                .unwrap()
                .unwrap();
            assert!(hit.matched);
            let bounds = |r: std::ops::Range<usize>| [r.start, r.end];
            assert_eq!(
                serde_json::json!([bounds(hit.start), hit.end.map(bounds)]),
                expected["bracket"]
            );
            let context = IndentContext::new(state, IndentOptions::default()).unwrap();
            assert_eq!(
                serde_json::json!(get_indentation(&context, ranges.last().unwrap().start).unwrap()),
                expected["indent"]
            );
            assert_eq!(
                serde_json::json!(foldable(state, state.text().line(2).unwrap().range).map(bounds)),
                expected["fold"]
            );
        }
        let origin = ranges[0].start;
        let mut hash = 2166136261u32;
        let mut stack = vec![(0, mount.tree().root_at(origin).unwrap())];
        while let Some((depth, node)) = stack.pop() {
            let r = node.range();
            for word in [
                depth,
                usize::from(node.term()),
                r.start,
                r.end,
                usize::from(node.is_packed()),
            ] {
                hash = (hash ^ word as u32).wrapping_mul(16777619);
            }
            stack.extend(node.children().rev().map(|c| (depth + 1, c)));
        }
        assert_eq!(Some(u64::from(hash)), expected["named"].as_u64());
        assert_eq!(syntax.parsed_to(), [3000, 3002, state.text().len()][stage]);
    }

    fn new(pin: Value, win: &mut Window, cx: &mut Context<Self>) -> Self {
        let parser = match pin["lang"].as_str().unwrap() {
            "cpp" => Parser::Cpp(cpp_language().clone()),
            "java" => Parser::Java(java_language().clone()),
            "rust" => Parser::Rust(rust_language().clone()),
            "xml" => Parser::Xml(xml_language().clone()),
            "wast" => Parser::Wast(wast_language().clone()),
            _ => unreachable!(),
        };
        let units: Vec<_> = pin["doc"].as_str().unwrap().encode_utf16().collect();
        let initial = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            markdown_utf16_with_code_language_resolver(
                Default::default(),
                Arc::new(move |_| Some(parser.clone())),
                None,
            ),
        )
        .unwrap();
        let view = EditorView::new(initial.clone());
        cx.spawn_in(win, async move |weak, cx| {
            let worker = markdown_code_worker_utf16();
            let stale = loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if let Some(stale) = weak
                    .update_in(cx, |s, _, cx| {
                        s.scroll.bounds_for_item(0)?;
                        let text = s.view.state().text();
                        let start = text.line(s.scroll.top_item() + 1).unwrap().range.start;
                        let end = text.line(s.scroll.bottom_item() + 1).unwrap().range.end;
                        assert!(start < end && end < 3000);
                        s.view
                            .set_viewport(Viewport::new(text, start..end, [start..end]).unwrap())
                            .unwrap();
                        s.check(s.view.state(), 0);
                        let ticket = worker.pending(&s.view).unwrap().unwrap();
                        assert!(
                            !worker
                                .run(&mut s.view, &ticket, 1, ())
                                .unwrap()
                                .unwrap()
                                .published
                        );
                        s.check(s.view.state(), 0);
                        let stale = worker.pending(&s.view).unwrap().unwrap();
                        let heading = "heading".encode_utf16().collect::<Vec<_>>();
                        s.view
                            .dispatch(&[TransactionSpec {
                                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                                    range: 0..5,
                                    insert: TextInput::Units(&heading),
                                }])),
                                ..Default::default()
                            }])
                            .unwrap();
                        s.check(s.view.state(), 1);
                        cx.notify();
                        Some(stale)
                    })
                    .unwrap()
                {
                    break stale;
                }
            };
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            weak.update_in(cx, |s, _, cx| {
                assert!(
                    worker
                        .run(&mut s.view, &stale, usize::MAX, ())
                        .unwrap()
                        .is_none()
                );
                let current = worker.pending(&s.view).unwrap().unwrap();
                assert!(
                    worker
                        .run(&mut s.view, &current, usize::MAX, ())
                        .unwrap()
                        .unwrap()
                        .published
                );
                s.check(s.view.state(), 2);
                s.check(&initial, 0);
                assert!(worker.pending(&s.view).unwrap().is_none());
                println!(
                    "{}: partial, edited, stale discarded, EOF, retained",
                    s.pin["lang"]
                );
                cx.quit();
            })
            .unwrap();
        })
        .detach();
        Self {
            pin,
            view,
            scroll: ScrollHandle::new(),
        }
    }
}
impl Render for Fence {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let source = String::from_utf16(&self.view.state().text().to_units()).unwrap();
        div()
            .id("fence")
            .w(px(400.))
            .h(px(22.))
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
    let mut args = std::env::args().skip(1);
    let lang = args.next().unwrap();
    let input = std::fs::read_to_string(args.next().unwrap()).unwrap();
    let pin = input
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|p| p["lang"] == lang && p["host"] == "markdown" && p["growing"] == false)
        .unwrap();
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Fence::new(pin, win, cx))
            })
            .unwrap();
        },
    );
}
