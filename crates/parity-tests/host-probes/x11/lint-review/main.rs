use std::{
    task::{Context as TaskContext, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, READ_ONLY, Transaction,
    commands::delete_char_backward,
    lint::{
        Action, Diagnostic, DiagnosticMessageRenderer, LintConfig, LintGutterConfig,
        LintGutterHover, LintGutterTooltipContent, LintGutterTooltipPlan, LintPanelKeyAction,
        LintSession, LintSource, LintState, Severity, active_lint_gutter_tooltip,
        capture_lint_gutter_tooltip_at, close_lint_gutter_tooltip, force_linting, lint_gutter,
        lint_panel_key_action, linter, open_lint_gutter_tooltip, open_lint_panel,
    },
    merge::{MergeView, ProjectionRow, Side},
    view::{
        keymap::KeyEvent,
        tooltips::{TooltipPoint, TooltipRect},
    },
};
use gpui::{
    App, Context, FocusHandle, IntoElement, KeyDownEvent, MouseMoveEvent, Render, Window,
    WindowOptions, div, prelude::*, px, rgb,
};

const MARKER: TooltipRect = TooltipRect {
    left: 16.,
    top: 16.,
    right: 32.,
    bottom: 32.,
};
const TIP: TooltipRect = TooltipRect {
    left: 16.,
    top: 32.,
    right: 190.,
    bottom: 58.,
};

fn contains(rect: TooltipRect, p: TooltipPoint) -> bool {
    (rect.left..rect.right).contains(&p.x) && (rect.top..rect.bottom).contains(&p.y)
}
fn box_at(r: TooltipRect) -> gpui::Div {
    div()
        .absolute()
        .left(px(r.left as f32))
        .top(px(r.top as f32))
        .w(px((r.right - r.left) as f32))
        .h(px((r.bottom - r.top) as f32))
}

struct Message {
    label: String,
    background: u32,
}
fn message(d: &Diagnostic, view: &MergeView) -> Message {
    d.render_message
        .as_ref()
        .and_then(|f| f.render(view))
        .unwrap_or_else(|| Message {
            label: d.message.clone(),
            background: 0xffffff,
        })
}

fn transaction_shape(tr: &Transaction) -> String {
    format!(
        "{}:{}:{}:{}",
        u8::from(!tr.changes().is_empty()),
        u8::from(tr.selection().is_some()),
        u8::from(tr.scroll_into_view()),
        tr.effects().len()
    )
}

struct Review {
    transactions: Vec<String>,
    merge: MergeView,
    a: FocusHandle,
    b: FocusHandle,
    list: FocusHandle,
    root: FocusHandle,
    gutter: LintGutterTooltipContent,
    hover: LintGutterHover,
    plan: Option<LintGutterTooltipPlan>,
    on_marker: bool,
    armed: bool,
    tip: Option<Message>,
    panel: Option<Message>,
}
impl Review {
    fn source(state: &EditorState) -> Vec<Diagnostic> {
        assert!(state.read_only());
        let mut row = Diagnostic::new(0..3, Severity::Error, "fallback");
        row.render_message = Some(DiagnosticMessageRenderer::new(|view: &MergeView| Message {
            label: format!("review:{}", view.state(Side::A).text().as_str()),
            background: 0x2fa578,
        }));
        row.source = Some("audit".into());
        row.actions.push(Action::new("Patch", |_, range| {
            Ok(Transaction::new(ChangeSet::single(Change::new(
                range.end..range.end,
                format!("!{}", range.start),
            ))?))
        }));
        vec![row]
    }
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let a = EditorState::with_extensions(
            "old",
            Extension::group([
                READ_ONLY.of(true),
                lint_gutter(LintGutterConfig {
                    hover_time: Some(Duration::from_millis(240)),
                    ..Default::default()
                }),
                linter(
                    Some(LintSource::new(Self::source)),
                    LintConfig {
                        delay: Some(Duration::from_secs(60)),
                        ..Default::default()
                    },
                ),
            ]),
        )
        .unwrap();
        let mut merge = MergeView::new(a, EditorState::new("new"), Default::default()).unwrap();
        let a = merge.state(Side::A);
        let now = Instant::now();
        let mut session = LintSession::new(a, now);
        let (mut batch, mut futures) = force_linting(&mut session, a, now).unwrap();
        let Poll::Ready(found) = futures[0]
            .as_mut()
            .poll(&mut TaskContext::from_waker(Waker::noop()))
        else {
            panic!("synchronous review provider")
        };
        let publish = batch.complete_for(a, 0, found, now).unwrap().unwrap();
        assert!(
            publish.effects()[0]
                .get(codemirror_rs::lint::set_shared_diagnostics_effect())
                .is_some()
        );
        let transactions = vec![transaction_shape(&publish)];
        merge.dispatch(Side::A, publish).unwrap();
        let gutter = capture_lint_gutter_tooltip_at(merge.state(Side::A), 0)
            .unwrap()
            .unwrap();
        let b = cx.focus_handle();
        b.focus(win, cx);
        Self {
            transactions,
            merge,
            a: cx.focus_handle(),
            b,
            list: cx.focus_handle(),
            root: cx.focus_handle(),
            gutter,
            hover: Default::default(),
            plan: None,
            on_marker: false,
            armed: false,
            tip: None,
            panel: None,
        }
    }
    fn state(&self) -> &EditorState {
        self.merge.state(Side::A)
    }
    fn dispatch(&mut self, tr: Transaction) {
        self.transactions.push(transaction_shape(&tr));
        self.merge.dispatch(Side::A, tr).unwrap();
        let lint = LintState::get(self.state()).unwrap();
        if !lint.panel_open() {
            self.panel = None;
        } else if self.panel.is_none() {
            self.panel = lint
                .panel_diagnostics()
                .first()
                .map(|d| message(d, &self.merge));
        }
        match active_lint_gutter_tooltip(self.state()) {
            None => self.tip = None,
            Some(active) if self.tip.is_none() => {
                self.tip = Some(message(&active.plan.diagnostics[0], &self.merge))
            }
            _ => (),
        }
    }
    fn snapshot(&mut self, win: &Window) {
        let transactions = std::mem::take(&mut self.transactions).join(",");
        let focus = if self.list.is_focused(win) {
            "list"
        } else if self.a.is_focused(win) {
            "A"
        } else if self.b.is_focused(win) {
            "B"
        } else {
            "other"
        };
        let s = self.state().selection().main();
        println!(
            "review A={} B={} focus={} tip={} panel={} selection={}:{} tx=[{transactions}]",
            self.state().text().as_str(),
            self.merge.state(Side::B).text().as_str(),
            focus,
            self.tip.as_ref().map_or("-", |m| &m.label),
            self.panel.as_ref().map_or("-", |m| &m.label),
            s.anchor(),
            s.head()
        );
    }
    fn key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if key == "f12" {
            cx.quit();
            return;
        }
        if key == "f4" {
            self.snapshot(win);
            return;
        }
        if key == "f2" {
            self.a.focus(win, cx);
        } else if key.eq_ignore_ascii_case("m")
            && ev.keystroke.modifiers.control
            && ev.keystroke.modifiers.shift
            && self.a.is_focused(win)
        {
            if let Some(tr) = open_lint_panel(self.state()) {
                self.dispatch(tr);
            }
            self.list.focus(win, cx);
        } else if self.list.is_focused(win) {
            let name = match key {
                "end" => "End",
                "escape" => "Escape",
                "enter" => "Enter",
                k => k,
            };
            if let Some(action) =
                lint_panel_key_action(self.state(), KeyEvent::new(name, Default::default()))
            {
                match action {
                    LintPanelKeyAction::Select(tr) => self.dispatch(tr),
                    LintPanelKeyAction::CloseAndFocusEditor(tr) => {
                        self.dispatch(tr);
                        self.a.focus(win, cx);
                    }
                    LintPanelKeyAction::FocusEditor => self.a.focus(win, cx),
                    LintPanelKeyAction::RunAction { .. } => {
                        if let Some(tr) = action.plan_action(self.state()).unwrap() {
                            self.dispatch(tr);
                        }
                    }
                    LintPanelKeyAction::Keep => (),
                }
            }
        } else if self.a.is_focused(win)
            && key == "backspace"
            && let Some(tr) = delete_char_backward(self.state()).unwrap()
        {
            self.dispatch(tr);
        }
        cx.notify();
    }
    fn motion(&mut self, ev: &MouseMoveEvent, win: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let p = TooltipPoint {
            x: f32::from(ev.position.x).into(),
            y: f32::from(ev.position.y).into(),
        };
        let hit = contains(MARKER, p);
        if hit && !self.on_marker {
            self.plan = self.gutter.plan(self.state()).unwrap();
            if let Some(plan) = &self.plan {
                self.hover.enter(now, plan.tooltip().delay);
            }
        }
        self.on_marker = hit;
        let over_tip = self.tip.is_some() && contains(TIP, p);
        if self.hover.pointer_move(now, p, MARKER, hit, over_tip)
            && let Some(close) = close_lint_gutter_tooltip(self.state())
        {
            self.dispatch(close);
            cx.notify();
        }
        self.arm(win, cx);
    }
    fn arm(&mut self, win: &Window, cx: &mut Context<Self>) {
        let Some(due) = self.hover.deadline() else {
            return;
        };
        if self.armed {
            return;
        }
        self.armed = true;
        cx.spawn_in(win, async move |entity, cx| {
            cx.background_executor()
                .timer(due.saturating_duration_since(Instant::now()))
                .await;
            let _ = entity.update_in(cx, |view, win, cx| {
                view.armed = false;
                if view.hover.poll(Instant::now())
                    && let Some(plan) = &view.plan
                    && let Some(ProjectionRow::Line { range, .. }) =
                        view.merge.projection().rows(Side::A).first()
                    && let Some(tr) =
                        open_lint_gutter_tooltip(view.state(), range.start, plan.tooltip().clone())
                            .unwrap()
                {
                    view.dispatch(tr);
                    cx.notify();
                }
                view.arm(win, cx);
            });
        })
        .detach();
    }
}
impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = div()
            .absolute()
            .left(px(48.))
            .top(px(16.))
            .track_focus(&self.a)
            .child(self.state().text().as_str().to_owned());
        let b = div()
            .absolute()
            .left(px(220.))
            .top(px(16.))
            .track_focus(&self.b)
            .child(self.merge.state(Side::B).text().as_str().to_owned());
        div()
            .relative()
            .track_focus(&self.root)
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0))
            .child(a)
            .child(b)
            .child(box_at(MARKER).bg(rgb(0xff4433)))
            .children(
                self.tip
                    .as_ref()
                    .map(|m| box_at(TIP).bg(rgb(m.background)).child(m.label.clone())),
            )
            .children(self.panel.as_ref().map(|m| {
                div()
                    .absolute()
                    .left(px(16.))
                    .top(px(90.))
                    .w(px(184.))
                    .h(px(28.))
                    .bg(rgb(m.background))
                    .track_focus(&self.list)
                    .child(m.label.clone())
            }))
            .when(self.panel.is_some(), |root| {
                root.child(
                    div()
                        .absolute()
                        .left(px(200.))
                        .top(px(90.))
                        .w(px(28.))
                        .h(px(28.))
                        .child("×")
                        .id("close")
                        .role(gpui::Role::Button)
                        .aria_label("close")
                        .on_click(cx.listener(|view, _, window, cx| {
                            if let Some(tr) = codemirror_rs::lint::close_lint_panel(view.state()) {
                                view.dispatch(tr);
                                // Removing the clicked control does not focus the editor.
                                view.root.focus(window, cx);
                                cx.notify();
                            }
                        })),
                )
            })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|view, e, win, cx| view.motion(e, win, cx)))
    }
}
fn main() {
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs lint review");
                cx.new(|cx| Review::new(win, cx))
            })
            .unwrap();
        },
    );
}
