//! Deliver two real GPUI timers after a private ensure. Compare dispatch and strict errors.
use codemirror_rs::{
    language::{
        java::{
            JavaUnitClockScheduler, JavaUnitIdleClock, JavaUnitViewport, JavaUnitViewportError,
            java_syntax_utf16,
        },
        json::{
            JsonUnitClockScheduler, JsonUnitIdleClock, JsonUnitViewport, JsonUnitViewportError,
            json_syntax_utf16,
        },
        lezer::ParseError,
        rust::{
            RustUnitClockScheduler, RustUnitIdleClock, RustUnitViewport, RustUnitViewportError,
            rust_syntax_utf16,
        },
        wast::{
            WastUnitClockScheduler, WastUnitIdleClock, WastUnitViewport, WastUnitViewportError,
            wast_syntax_utf16,
        },
        xml::{
            XmlUnitClockScheduler, XmlUnitIdleClock, XmlUnitViewport, XmlUnitViewportError,
            xml_syntax_utf16,
        },
        yaml::{
            YamlUnitClockScheduler, YamlUnitIdleClock, YamlUnitViewport, YamlUnitViewportError,
            frontmatter_language::utf16::{
                FrontmatterWorkerLanguage, yaml_frontmatter_syntax_utf16,
            },
            yaml_syntax_utf16,
        },
    },
    language_data::{
        java_language, json_language, rust_language, wast_language, xml_language, yaml_language,
    },
    utf16::{
        CandidateFilterResult, EditorSelection, EditorState, Extension, StateConfig, TextInput,
        view::{EditorView, Viewport},
    },
};
use gpui::{App, Context, Render, ScrollHandle, Window, WindowOptions, div, prelude::*, px};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

struct Direct {
    view: EditorView,
    pin: Value,
    calls: Arc<AtomicUsize>,
    retained: EditorState,
    scroll: ScrollHandle,
}
impl Direct {
    fn new(pin: Value, win: &mut Window, cx: &mut Context<Self>) -> Self {
        let wast = pin["lang"] == "wast";
        let rust = pin["lang"] == "rust";
        let java = pin["lang"] == "java";
        let recovered = pin["lang"] == "yaml-recovered";
        let mixed = recovered || pin["lang"] == "yaml-mixed";
        let yaml = mixed || pin["lang"] == "yaml";
        let invalid = pin["invalid"].as_bool().unwrap();
        let json = pin["lang"] == "json";
        let mut doc = if yaml {
            "--- [item]\n"
        } else if wast {
            "(func $item)\n"
        } else if rust {
            "fn item() {}\n"
        } else if java {
            "class Item {}\n"
        } else {
            "<item/>\n"
        }
        .repeat(645);
        if json {
            doc = "[\n".to_string()
                + &"{\"n\":1},\n".repeat(645)
                + if invalid { "!]" } else { "null]" };
        } else if invalid {
            doc.push_str(if yaml {
                "--- [}"
            } else if wast {
                ")"
            } else if rust {
                "fn ("
            } else if java {
                "class !"
            } else {
                "<abc a=/>"
            });
        }
        if recovered {
            doc = vec!["--- [?, value]"; 680].join("\n");
        } else if mixed {
            doc.insert_str(0, "---\ntitle: ok\n---\n");
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let config = StateConfig::default().with_candidate_filter(move |tr| {
            if !tr.plan().effects.is_empty() {
                count.fetch_add(1, Ordering::Relaxed);
            }
            Ok(CandidateFilterResult::Keep)
        });
        let ext = if mixed {
            FrontmatterWorkerLanguage::with_yaml(yaml_language().configure(Some(!recovered), None))
                .timed_extension(|| 0)
        } else if yaml {
            yaml_language()
                .configure(Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        } else if json {
            json_language()
                .configure(Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        } else if java {
            java_language()
                .configure(None, Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        } else if wast {
            wast_language()
                .configure(Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        } else if rust {
            rust_language()
                .configure(Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        } else {
            xml_language()
                .configure(Some(true), None)
                .timed_viewport_extension_utf16(|| 0)
        };
        let state = EditorState::new_with_extensions(
            TextInput::Units(
                &doc.encode_utf16()
                    .map(|u| if recovered && u == 63 { 0xd801 } else { u })
                    .collect::<Vec<_>>(),
            ),
            EditorSelection::single(0, 0),
            Extension::group([ext, config.into()]),
        )
        .unwrap();
        cx.spawn_in(win, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if weak
                    .update_in(cx, |s, _, _| {
                        if s.scroll.bounds_for_item(0).is_none() {
                            return false;
                        }
                        let t = s.view.state().text();
                        let r = t.line(s.scroll.top_item() + 1).unwrap().range.start
                            ..t.line(s.scroll.bottom_item() + 1).unwrap().range.end;
                        assert!(r.start < r.end && r.end < 3000);
                        s.view
                            .set_viewport(Viewport::new(t, r.clone(), std::iter::once(r)).unwrap())
                            .unwrap();
                        macro_rules! ensure {
                            ($viewport:ident) => {
                                $viewport::default()
                                    .ensure(&s.retained, 4200, usize::MAX)
                                    .unwrap()
                                    .1
                                    .unwrap()
                            };
                        }
                        if mixed {
                            FrontmatterWorkerLanguage::ensure(&s.retained, 4200, usize::MAX)
                                .unwrap()
                                .unwrap();
                        } else if yaml {
                            ensure!(YamlUnitViewport);
                        } else if json {
                            ensure!(JsonUnitViewport);
                        } else if wast {
                            ensure!(WastUnitViewport);
                        } else if rust {
                            ensure!(RustUnitViewport);
                        } else if java {
                            ensure!(JavaUnitViewport);
                        } else {
                            ensure!(XmlUnitViewport);
                        }
                        s.check("start");
                        true
                    })
                    .unwrap()
                {
                    break;
                }
            }
            for phase in ["yielded", "done"] {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                weak.update_in(cx, |s, _, cx| {
                    let mut now = if phase == "yielded" { 0 } else { 1000 };
                    macro_rules! wake {
                        ($worker:ident,$clock:ident,$err:ident) => {{
                            let w = $worker::view_worker();
                            let ticket = w.pending(&s.view).unwrap().unwrap();
                            match w.run(
                                &mut s.view,
                                &ticket,
                                usize::MAX,
                                $clock {
                                    now_ms: &mut || {
                                        if phase == "yielded" {
                                            now += 101;
                                        }
                                        now
                                    },
                                    time_remaining_ms: None,
                                    input_pending: None,
                                },
                            ) {
                                Ok(Some(_)) => Value::Null,
                                Err($err::Parse(ParseError::UnexpectedToken {
                                    offset, ..
                                })) => json!(offset),
                                other => panic!("unexpected wake {other:?}"),
                            }
                        }};
                    }
                    let error = if yaml {
                        wake!(
                            YamlUnitClockScheduler,
                            YamlUnitIdleClock,
                            YamlUnitViewportError
                        )
                    } else if json {
                        wake!(
                            JsonUnitClockScheduler,
                            JsonUnitIdleClock,
                            JsonUnitViewportError
                        )
                    } else if java {
                        wake!(
                            JavaUnitClockScheduler,
                            JavaUnitIdleClock,
                            JavaUnitViewportError
                        )
                    } else if wast {
                        wake!(
                            WastUnitClockScheduler,
                            WastUnitIdleClock,
                            WastUnitViewportError
                        )
                    } else if rust {
                        wake!(
                            RustUnitClockScheduler,
                            RustUnitIdleClock,
                            RustUnitViewportError
                        )
                    } else {
                        wake!(
                            XmlUnitClockScheduler,
                            XmlUnitIdleClock,
                            XmlUnitViewportError
                        )
                    };
                    if phase == "done" {
                        assert_eq!(error, s.pin["error"]);
                    } else {
                        assert!(error.is_null());
                    }
                    s.check(phase);
                    if phase == "done" {
                        println!(
                            "direct {} invalid={invalid} private, yielded, done error={error}",
                            s.pin["lang"]
                        );
                        cx.quit();
                    }
                })
                .unwrap();
            }
        })
        .detach();
        Self {
            view: EditorView::new(state.clone()),
            retained: state,
            pin,
            calls,
            scroll: ScrollHandle::new(),
        }
    }
    fn check(&self, phase: &str) {
        macro_rules! snap {
            ($syntax:ident,$vp:ident,$worker:ident) => {{
                let public = $syntax(self.view.state()).unwrap().unwrap();
                assert_eq!(
                    $syntax(&self.retained)
                        .unwrap()
                        .unwrap()
                        .tree()
                        .root()
                        .range()
                        .end,
                    self.pin["start"][0].as_u64().unwrap() as usize
                );
                let work = $vp::default();
                let state = self.view.state();
                let mut lo = 0;
                let mut hi = state.text().len() + 1;
                while hi - lo > 1 {
                    let mid = lo + (hi - lo) / 2;
                    if work.available(state, mid).unwrap() {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                json!([
                    public.tree().root().range().end,
                    lo,
                    self.calls.load(Ordering::Relaxed),
                    work.available(state, 4200).unwrap(),
                    $worker::view_worker()
                        .pending(&self.view)
                        .unwrap()
                        .is_some()
                ])
            }};
        }
        let row = if self.pin["lang"] == "yaml-mixed" || self.pin["lang"] == "yaml-recovered" {
            let state = self.view.state();
            let syntax = yaml_frontmatter_syntax_utf16(state).unwrap().unwrap();
            assert_eq!(
                yaml_frontmatter_syntax_utf16(&self.retained)
                    .unwrap()
                    .unwrap()
                    .wrapper
                    .root()
                    .range()
                    .end,
                self.pin["start"][0].as_u64().unwrap() as usize
            );
            let regions: Vec<_> = yaml_language()
                .find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect();
            let ready = FrontmatterWorkerLanguage::ready_to(state).unwrap().unwrap();
            json!([
                syntax.wrapper.root().range().end,
                ready,
                self.calls.load(Ordering::Relaxed),
                ready >= 4200,
                YamlUnitClockScheduler::view_worker()
                    .pending(&self.view)
                    .unwrap()
                    .is_some(),
                regions,
                state
                    .language_data_at::<codemirror_rs::utf16::commands::CommentTokens>(
                        "commentTokens",
                        5,
                        codemirror_rs::Assoc::Before
                    )
                    .unwrap()
                    .len()
            ])
        } else if self.pin["lang"] == "yaml" {
            snap!(yaml_syntax_utf16, YamlUnitViewport, YamlUnitClockScheduler)
        } else if self.pin["lang"] == "json" {
            snap!(json_syntax_utf16, JsonUnitViewport, JsonUnitClockScheduler)
        } else if self.pin["lang"] == "java" {
            snap!(java_syntax_utf16, JavaUnitViewport, JavaUnitClockScheduler)
        } else if self.pin["lang"] == "wast" {
            snap!(wast_syntax_utf16, WastUnitViewport, WastUnitClockScheduler)
        } else if self.pin["lang"] == "rust" {
            snap!(rust_syntax_utf16, RustUnitViewport, RustUnitClockScheduler)
        } else {
            snap!(xml_syntax_utf16, XmlUnitViewport, XmlUnitClockScheduler)
        };
        assert_eq!(row, self.pin[phase], "{phase}: {}", self.pin);
    }
}
impl Render for Direct {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("direct")
            .w(px(400.))
            .h(px(42.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children((0..12).map(|i| {
                div().h(px(20.)).child(String::from_utf16_lossy(
                    &self
                        .view
                        .state()
                        .text()
                        .line(i + 1)
                        .unwrap()
                        .text
                        .to_units(),
                ))
            }))
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let pin = std::fs::read_to_string(&args[3])
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|p| p["lang"] == args[1] && p["invalid"] == (args[2] == "true"))
        .unwrap();
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Direct::new(pin, win, cx))
            })
            .unwrap();
        },
    );
}
