//! Run retained-source.mjs against a GPUI scroller and two platform focus handles.
use codemirror_rs::{
    EditError,
    lint::{
        Severity,
        utf16::batch::{
            ActionHost, Diagnostic, SET_DIAGNOSTICS_EFFECT, diagnostic_count, for_each_diagnostic,
            providers::{LintHost, LintSource, LintViewDriver, linter},
        },
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, TextInput,
        TransactionPlan,
        view::{EditorView, Viewport, update_listener},
    },
};
use gpui::{
    App, AsyncWindowContext, Context, FocusHandle, Render, ScrollHandle, Window, WindowOptions,
    div, prelude::*, px,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

struct Host {
    view: EditorView,
    window: AsyncWindowContext,
    focus: FocusHandle,
}
impl ActionHost for Host {
    fn view(&self) -> &EditorView {
        &self.view
    }
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), EditError> {
        self.view.dispatch(&[plan.as_spec()])?;
        Ok(())
    }
    fn focus(&mut self) {
        let focused = self
            .window
            .update(|win, cx| {
                self.focus.focus(win, cx);
                self.focus.is_focused(win)
            })
            .unwrap();
        self.view.set_focus(focused).unwrap();
    }
}
impl LintHost for Host {
    fn view_mut(&mut self) -> &mut EditorView {
        &mut self.view
    }
}

fn select(len: usize, head: usize) -> TransactionPlan {
    let mut tr = TransactionPlan::new(ChangeSet::of(len, []).unwrap());
    tr.selection = Some(EditorSelection::single(head, head));
    tr
}
struct Scene {
    owner: Option<LintViewDriver>,
    editor: FocusHandle,
    other: FocusHandle,
    scroll: ScrollHandle,
    phase: String,
    slot: Compartment,
    resume: Arc<AtomicBool>,
    notifications: Arc<AtomicUsize>,
}
impl Scene {
    fn new(phase: String, win: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.focus_handle();
        let other = cx.focus_handle();
        other.focus(win, cx);
        let resume = Arc::new(AtomicBool::new(false));
        let slot = Compartment::new();
        let source = LintSource::with_retained_view({
            let phase = phase.clone();
            let resume = resume.clone();
            let timer = cx.background_executor().clone();
            move |v| {
                let first = v.read().unwrap();
                assert_eq!(first.viewport.interval().start, 0);
                assert!(first.viewport.interval().end < first.state.text().len());
                let (resume, timer, phase) = (resume.clone(), timer.clone(), phase.clone());
                async move {
                    loop {
                        timer.timer(Duration::from_millis(10)).await;
                        if resume.load(SeqCst) {
                            break;
                        }
                    }
                    let last = v.read()?;
                    let len = last.state.text().len();
                    let range = &last.viewport.visible_ranges()[0];
                    assert!(range.start > 0 && range.end == len);
                    println!(
                        "{phase} read sameDoc={} len={len} head={} visible=bottom",
                        u8::from(last.state.text().same_node(first.state.text())),
                        last.state.selection().main().head()
                    );
                    v.dispatch(select(len, len))?;
                    v.focus()?;
                    let after = v.read()?;
                    println!(
                        "{phase} callback head={} focus={}",
                        after.state.selection().main().head(),
                        u8::from(after.focused)
                    );
                    Ok(vec![Arc::new(Diagnostic::new(
                        len - 1..len,
                        Severity::Warning,
                        phase.encode_utf16().collect(),
                    ))])
                }
            }
        });
        let notifications = Arc::new(AtomicUsize::new(0));
        let observe = update_listener({
            let n = notifications.clone();
            move |u| {
                for step in u.transactions() {
                    if step
                        .transaction()
                        .effects
                        .iter()
                        .any(|e| e.get(&SET_DIAGNOSTICS_EFFECT).is_some())
                    {
                        n.fetch_add(1, SeqCst);
                    }
                }
                Ok(())
            }
        });
        let state = EditorState::new_with_extensions(
            TextInput::Units(
                &vec!["abcd"; 500]
                    .join("\n")
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            ),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(linter(Some(source), Default::default())), observe]),
        )
        .unwrap();
        let owner = LintViewDriver::new(Host {
            view: EditorView::new(state),
            window: win.to_async(cx),
            focus: editor.clone(),
        });
        cx.spawn_in(win, async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if entity
                    .update_in(cx, |s, win, cx| {
                        if s.scroll.bounds_for_item(499).is_none() {
                            return false;
                        }
                        s.start(win, cx);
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
            owner: Some(owner),
            editor,
            other,
            scroll: ScrollHandle::new(),
            phase,
            slot,
            resume,
            notifications,
        }
    }
    fn report_layout(&mut self) {
        let (first, last) = (self.scroll.top_item(), self.scroll.bottom_item());
        self.owner
            .as_mut()
            .unwrap()
            .with_host(|h| {
                let text = h.view().state().text();
                let provided = text.line(first + 1).unwrap().range.start
                    ..text.line(last + 1).unwrap().range.end;
                let vp = Viewport::new(text, provided.clone(), std::iter::once(provided)).unwrap();
                h.view_mut().set_viewport(vp).unwrap();
            })
            .unwrap();
    }
    fn start(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        self.report_layout();
        let owner = self.owner.as_mut().unwrap();
        let (mut batch, mut jobs) = owner.force().unwrap().unwrap();
        let view = owner.retained_view();
        let future = jobs.pop().unwrap();
        cx.spawn_in(win, async move |entity, cx| {
            let rows = future.await.unwrap();
            let row = rows[0].clone();
            let published = batch.complete(0, Ok(rows), Instant::now()).unwrap();
            let state = view.read().unwrap().state;
            let mut identity = false;
            for_each_diagnostic(&state, |r, d| {
                identity = r == row.range && Arc::ptr_eq(&row, &d)
            })
            .unwrap();
            entity
                .update_in(cx, |scene, win, cx| {
                    assert_eq!(scene.editor.is_focused(win), scene.owner.is_some());
                    assert_eq!(scene.other.is_focused(win), scene.owner.is_none());
                    println!(
                        "{} published={} notified={} count={} identity={}",
                        scene.phase,
                        u8::from(published),
                        scene.notifications.load(SeqCst),
                        diagnostic_count(&state).unwrap(),
                        u8::from(identity)
                    );
                    cx.quit();
                })
                .unwrap();
        })
        .detach();
        owner
            .with_host(|h| {
                let state = h.view().state();
                let len = state.text().len();
                let mut tr = select(len, 1);
                if self.phase.starts_with("edit") {
                    tr.changes =
                        ChangeSet::of(len, [Change::new(0..0, state.to_text(&[33]).unwrap())])
                            .unwrap();
                }
                h.dispatch(tr).unwrap();
            })
            .unwrap();
        self.scroll.scroll_to_bottom();
        cx.on_next_frame(win, Self::bottom);
        cx.notify();
    }
    fn bottom(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.scroll.bottom_item() != 499 {
            cx.on_next_frame(win, Self::bottom);
            cx.notify();
            return;
        }
        self.report_layout();
        if self.phase == "remove" {
            self.owner
                .as_mut()
                .unwrap()
                .with_host(|h| {
                    let mut tr = TransactionPlan::new(
                        ChangeSet::of(h.view().state().text().len(), []).unwrap(),
                    );
                    tr.effects.push(self.slot.reconfigure(Extension::default()));
                    h.dispatch(tr).unwrap();
                })
                .unwrap();
        }
        if self.phase.ends_with("destroy") {
            self.owner.take();
        }
        self.resume.store(true, SeqCst);
        cx.notify();
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().track_focus(&self.other).child("peer");
        if let Some(owner) = &self.owner {
            let state = owner.retained_view().read().unwrap().state;
            root = root.child(
                div()
                    .id("editor")
                    .track_focus(&self.editor)
                    .w(px(240.))
                    .h(px(100.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(
                        String::from_utf16(&state.text().to_units())
                            .unwrap()
                            .lines()
                            .map(|s| div().h(px(20.)).child(s.to_string())),
                    ),
            );
        }
        root
    }
}
fn main() {
    let phase = std::env::args().nth(1).expect("scenario");
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                cx.new(|cx| Scene::new(phase, win, cx))
            })
            .unwrap();
        },
    );
}
