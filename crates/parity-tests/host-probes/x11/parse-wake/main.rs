use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    language::wast::{
        WastUnitClockScheduler, WastUnitIdleClock, WastUnitSyntax, wast_syntax_utf16,
    },
    language_data::wast_language,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, TextInput,
        TransactionChanges, TransactionSpec,
        view::{EditorView, Viewport, update_listener},
    },
};
use gpui::{App, Context, Render, ScrollHandle, Task, Window, WindowOptions, div, prelude::*, px};

type Events = Arc<Mutex<Vec<&'static str>>>;

struct Scene {
    phase: String,
    scroll: ScrollHandle,
    slot: Compartment,
    events: Events,
    view: Option<EditorView>,
    original: Option<(EditorState, Arc<WastUnitSyntax>)>,
    timer: Option<Task<()>>,
    start: Instant,
    issued: usize,
    wakes: usize,
}

impl Scene {
    fn new(phase: String, win: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(win, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if weak
                    .update_in(cx, |s, win, cx| {
                        if s.scroll.bounds_for_item(90).is_none() {
                            return false;
                        }
                        s.mount(win, cx);
                        true
                    })
                    .unwrap()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            phase,
            scroll: ScrollHandle::new(),
            slot: Compartment::new(),
            events: Events::default(),
            view: None,
            original: None,
            timer: None,
            start: Instant::now(),
            issued: 0,
            wakes: 0,
        }
    }

    fn mount(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        eprintln!("mount parser in measured window: {}", self.phase);
        let events = self.events.clone();
        let observe = update_listener(move |u| {
            if u.doc_changed() || u.transactions().is_empty() {
                return Ok(());
            }
            if let (Some(old), Some(new)) = (
                wast_syntax_utf16(u.start_state()).unwrap(),
                wast_syntax_utf16(u.state()).unwrap(),
            ) && !Arc::ptr_eq(&old, &new)
            {
                events.lock().unwrap().push(if new.complete() {
                    "full"
                } else if new.parsed_to() == u.viewport().interval().end {
                    "visible"
                } else {
                    "other"
                });
            }
            Ok(())
        });
        let units = (";;".to_string() + &"x".repeat(76) + "\n")
            .repeat(256)
            .encode_utf16()
            .collect::<Vec<_>>();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            Extension::group([
                self.slot.of(wast_language()
                    .stock_viewport_extension_utf16(NonZeroUsize::new(20_000).unwrap())),
                observe,
            ]),
        )
        .unwrap();
        self.original = Some((state.clone(), wast_syntax_utf16(&state).unwrap().unwrap()));
        self.view = Some(EditorView::new(state));
        self.start = Instant::now();
        self.report_geometry();
        self.arm(win, cx);
        self.scroll.scroll_to_item(90);
        cx.on_next_frame(win, Self::before_wake);
        cx.notify();
    }

    fn report_geometry(&mut self) {
        let view = self.view.as_mut().unwrap();
        let text = view.state().text();
        let span = text.line(self.scroll.top_item() + 1).unwrap().range.start
            ..text.line(self.scroll.bottom_item() + 1).unwrap().range.end;
        view.set_viewport(Viewport::new(text, span.clone(), std::iter::once(span)).unwrap())
            .unwrap();
    }

    fn before_wake(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.scroll.bottom_item() < 90 {
            cx.on_next_frame(win, Self::before_wake);
            cx.notify();
            return;
        }
        self.report_geometry();
        let view = self.view.as_mut().unwrap();
        eprintln!(
            "before wake: rows {}..{}",
            self.scroll.top_item(),
            self.scroll.bottom_item()
        );
        let vp = view.viewport().interval().end;
        let first = &self.original.as_ref().unwrap().1;
        let len = view.state().text().len();
        assert!(vp > 3000 && vp < len - 1000 && first.parsed_to() < vp);
        if self.phase == "edit" {
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: len..len,
                    insert: TextInput::Units(&[41]),
                }])),
                ..Default::default()
            }])
            .unwrap();
            let s = wast_syntax_utf16(view.state()).unwrap().unwrap();
            assert!(s.parsed_to() >= vp && !s.complete());
        }
        let worker = WastUnitClockScheduler::view_worker();
        assert!(worker.pending(view).unwrap().is_some());
        assert!(self.events.lock().unwrap().is_empty() && self.wakes == 0);
        if self.phase == "detach" {
            view.dispatch(&[TransactionSpec {
                effects: &[self.slot.reconfigure(Extension::default())],
                ..Default::default()
            }])
            .unwrap();
            assert!(worker.pending(view).unwrap().is_none());
            self.timer.take(); // Cancel the actual platform timer, not just its parser ticket.
            cx.spawn_in(win, async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(550))
                    .await;
                weak.update_in(cx, |s, _, cx| {
                    assert_eq!(s.wakes, 0);
                    assert!(s.events.lock().unwrap().is_empty());
                    println!("parse-wake=detach silent");
                    cx.quit();
                })
                .unwrap();
            })
            .detach();
        }
    }

    fn arm(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let worker = WastUnitClockScheduler::view_worker();
        let Some(ticket) = worker.pending(self.view.as_ref().unwrap()).unwrap() else {
            return;
        };
        self.issued += 1;
        let due = Instant::now();
        self.timer = Some(cx.spawn_in(win, async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            weak.update_in(cx, move |s, win, cx| {
                assert!(due.elapsed() >= Duration::from_millis(95));
                s.wakes += 1;
                eprintln!("deliver wake {}", s.wakes);
                let view = s.view.as_mut().unwrap();
                let clock = s.start;
                worker
                    .run(
                        view,
                        &ticket,
                        usize::MAX,
                        WastUnitIdleClock {
                            now_ms: &mut || clock.elapsed().as_millis() as u64,
                            time_remaining_ms: None,
                            input_pending: None,
                        },
                    )
                    .unwrap()
                    .expect("the original ticket must observe the current view");
                if worker.pending(view).unwrap().is_some() {
                    s.arm(win, cx);
                } else {
                    let tree = wast_syntax_utf16(view.state()).unwrap().unwrap();
                    assert!(tree.complete());
                    if s.phase == "edit" {
                        assert_eq!(
                            tree.tree().root().children().next_back().unwrap().name(),
                            "⚠"
                        );
                    }
                    let (old, seed) = s.original.as_ref().unwrap();
                    assert!(Arc::ptr_eq(seed, &wast_syntax_utf16(old).unwrap().unwrap()));
                    assert_eq!(s.wakes, s.issued);
                    println!(
                        "parse-wake={} {}",
                        s.phase,
                        s.events.lock().unwrap().join(",")
                    );
                    cx.quit();
                }
            })
            .unwrap();
        }));
    }
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("source")
            .h(px(100.))
            .w(px(500.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children((0..256).map(|_| div().h(px(20.)).child(format!(";;{}", "x".repeat(76)))))
    }
}

fn main() {
    let phase = std::env::args().nth(1).expect("scroll, edit or detach");
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Scene::new(phase, win, cx))
            })
            .unwrap();
        },
    );
}
