//! Native replay of counterexamples.mjs. The platform owns list/editor focus;
//! EditorView owns the scheduler, transaction filters, mounted panel and hover.
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_rs::{
    Assoc, EditError,
    lint::{
        LintPanelRowId, Severity,
        utf16::batch::{
            Action, ActionHost, Diagnostic, diagnostic_count,
            hover::{LintTooltipPlan, lint_hover_tooltip, plan_lint_tooltip_at},
            panel::{
                PanelRowButtons, close_lint_panel, get_lint_panel, lint_panel_action_keys,
                lint_panel_key_action, open_lint_panel, select_panel_diagnostic,
            },
            providers::{
                LintConfig, LintFuture, LintSource, force_linting, lint_wait_time, linter,
                poll_linting,
            },
            workers::LintBatch,
        },
    },
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, Extension,
        StateConfig, TextInput, TransactionPlan, TransactionSpec,
        commands::delete_char_backward,
        view::{EditorView, tooltips::TooltipId, update_listener},
    },
    view::keymap::KeyEvent,
};
use gpui::{
    App, Context, FocusHandle, KeyDownEvent, MouseButton, Render, Window, WindowOptions, div,
    prelude::*, px, rgb,
};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn source(view: &EditorView, remount: bool) -> Vec<Arc<Diagnostic>> {
    let range = view.viewport().visible_ranges()[0].clone();
    println!("source visible={}..{}", range.start, range.end);
    let mut row = Diagnostic::new(range, Severity::Warning, units("one"));
    row.actions
        .push(Action::with_view(units("Fix"), move |host, range| {
            let state = host.view().state();
            host.dispatch(TransactionPlan::new(ChangeSet::of(
                state.text().len(),
                [Change::new(
                    range.end..range.end,
                    state.to_text(&units("!"))?,
                )],
            )?))?;
            let mut select =
                TransactionPlan::new(ChangeSet::of(host.view().state().text().len(), [])?);
            select.selection = Some(EditorSelection::single(range.start, range.end + 1));
            select.scroll_into_view = true;
            host.dispatch(select)?;
            if remount {
                host.dispatch(close_lint_panel(host.view().state())?.unwrap())?;
                assert!(get_lint_panel(host.view()).is_none());
                host.dispatch(open_lint_panel(host.view().state())?.unwrap())?;
            }
            host.focus();
            Ok(())
        }));
    vec![Arc::new(row)]
}

struct Host<'a, 'b> {
    view: &'a mut EditorView,
    focus: &'a FocusHandle,
    win: &'a mut Window,
    cx: &'a mut Context<'b, Live>,
}
impl ActionHost for Host<'_, '_> {
    fn view(&self) -> &EditorView {
        self.view
    }
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), EditError> {
        self.view.dispatch(&[plan.as_spec()])?;
        Ok(())
    }
    fn focus(&mut self) {
        self.focus.focus(self.win, self.cx);
        self.view
            .set_focus(self.focus.is_focused(self.win))
            .unwrap();
    }
}
struct Live {
    view: EditorView,
    editor: FocusHandle,
    list: FocusHandle,
    tip: Option<(TooltipId, LintTooltipPlan)>,
    buttons: HashMap<LintPanelRowId, PanelRowButtons>,
    armed: bool,
    row_selected: bool,
    initial_row: Option<LintPanelRowId>,
    hover_mode: bool,
}
impl Live {
    fn new(win: &mut Window, cx: &mut Context<Self>, hover_mode: bool, remount: bool) -> Self {
        let config = StateConfig::default()
            .with_read_only(hover_mode)
            .with_candidate_filter(move |candidate| {
                if hover_mode && candidate.plan().selection.is_some() {
                    let mut plan = candidate.plan().clone();
                    plan.selection = Some(EditorSelection::single(2, 1));
                    Ok(CandidateFilterResult::Replace(plan))
                } else {
                    Ok(CandidateFilterResult::Keep)
                }
            });
        let exts = Extension::group([
            config.into(),
            linter(
                Some(LintSource::with_view(move |view| source(view, remount))),
                LintConfig {
                    delay: Some(Duration::from_secs(if hover_mode { 1 } else { 60 })),
                    ..Default::default()
                },
            ),
            update_listener(|u| {
                for step in u.transactions() {
                    if !step.changes().is_empty() || step.selection_set() {
                        println!(
                            "action docChanged={} select={} reveal={}",
                            u8::from(!step.changes().is_empty()),
                            u8::from(step.selection_set()),
                            u8::from(step.transaction().scroll_into_view)
                        );
                    }
                }
                Ok(())
            }),
        ]);
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&units("abc")),
                EditorSelection::single(0, 0),
                exts,
            )
            .unwrap(),
        );
        if !hover_mode {
            let jobs = force_linting(&mut view).unwrap().unwrap();
            Self::run(jobs, win, cx);
        }
        Self {
            view,
            tip: None,
            buttons: HashMap::new(),
            armed: false,
            row_selected: false,
            initial_row: None,
            editor: cx.focus_handle(),
            list: cx.focus_handle(),
            hover_mode,
        }
    }

    fn run((mut batch, jobs): (LintBatch, Vec<LintFuture>), win: &Window, cx: &mut Context<Self>) {
        let Ok([future]): Result<[_; 1], _> = jobs.try_into() else {
            panic!("single-source scene")
        };
        cx.spawn_in(win, async move |entity, cx| {
            let result = future.await;
            let _ = entity.update_in(cx, |v, win, cx| {
                let Some(publish) = batch
                    .complete_for(v.view.state(), 0, result, Instant::now())
                    .unwrap()
                else {
                    return;
                };
                v.view.dispatch(&[publish.as_spec()]).unwrap();
                if let Some(open) = open_lint_panel(v.view.state()).unwrap() {
                    v.view.dispatch(&[open.as_spec()]).unwrap();
                    v.list.focus(win, cx);
                    v.view.set_focus(false).unwrap();
                }
                v.initial_row = get_lint_panel(&v.view)
                    .unwrap()
                    .presentation()
                    .active_descendant;
                cx.notify();
            });
        })
        .detach();
    }

    fn arm(&mut self, win: &Window, cx: &mut Context<Self>) {
        if self.armed {
            return;
        }
        let Some(wait) = lint_wait_time(&self.view, Instant::now()) else {
            return;
        };
        self.armed = true;
        cx.spawn_in(win, async move |entity, cx| {
            cx.background_executor().timer(wait).await;
            let _ = entity.update_in(cx, |v, win, cx| {
                v.armed = false;
                if let Some(jobs) = poll_linting(&mut v.view, Instant::now()).unwrap() {
                    Self::run(jobs, win, cx);
                }
                v.arm(win, cx);
            });
        })
        .detach();
    }
    fn select(&mut self, row: LintPanelRowId, cx: &mut Context<Self>) {
        if let Some(diagnostic) =
            get_lint_panel(&self.view).and_then(|p| p.presentation().diagnostic(row))
            && let Some(plan) = select_panel_diagnostic(self.view.state(), diagnostic).unwrap()
        {
            self.view.dispatch(&[plan.as_spec()]).unwrap();
            self.row_selected = true;
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke.key;
        if key == "f12" {
            let state = self.view.state();
            let selection = state.selection().main();
            let text = String::from_utf16(&state.text().to_units()).unwrap();
            let focused = self.editor.is_focused(win);
            println!(
                "after doc={text} count={} editorFocus={}",
                diagnostic_count(state).unwrap(),
                u8::from(focused)
            );
            assert!(focused && self.view.focused());
            println!("selection={}:{}", selection.anchor(), selection.head());
            let expected = if self.hover_mode {
                (2, 1)
            } else if self.row_selected {
                (0, 3)
            } else {
                (0, 4)
            };
            assert_eq!((selection.anchor(), selection.head()), expected);
            assert_eq!(text, "abc!");
            cx.quit();
        } else if self.list.is_focused(win) {
            if let Some(action) =
                lint_panel_key_action(self.view.state(), KeyEvent::new(key, Default::default()))
                    .unwrap()
            {
                action
                    .run_action(&mut Host {
                        view: &mut self.view,
                        focus: &self.editor,
                        win,
                        cx,
                    })
                    .unwrap();
            }
        } else if self.editor.is_focused(win) && key == "backspace" {
            assert!(self.view.state().read_only());
            assert!(delete_char_backward(self.view.state()).unwrap().is_none());
            println!(
                "backspace=0 doc={}",
                String::from_utf16(&self.view.state().text().to_units()).unwrap()
            );
        }
        cx.notify();
    }
    fn show(&mut self, pos: usize, cx: &mut Context<Self>) {
        if !self.hover_mode {
            return;
        }
        if let Some(plan) = plan_lint_tooltip_at(self.view.state(), pos, Assoc::After).unwrap() {
            let (id, effect) = plan.show();
            self.view
                .dispatch(&[TransactionSpec {
                    effects: &[effect],
                    ..Default::default()
                }])
                .unwrap();
            self.tip = Some((id, plan));
            cx.notify();
        }
    }
    fn active(&self) -> Option<(TooltipId, &LintTooltipPlan)> {
        let (id, plan) = self.tip.as_ref()?;
        lint_hover_tooltip()
            .active(self.view.state())?
            .tooltips()
            .iter()
            .any(|t| t.id() == *id)
            .then_some((*id, plan))
    }
    fn button(
        &mut self,
        target: RowTarget,
        button: usize,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let RowTarget::Tooltip(id, _) = target
            && Some(id) != self.active().map(|(id, _)| id)
        {
            return;
        }
        let mut host = Host {
            view: &mut self.view,
            focus: &self.editor,
            win,
            cx,
        };
        let now = Instant::now();
        match target {
            RowTarget::Tooltip(_, row) => self
                .tip
                .as_mut()
                .unwrap()
                .1
                .run_action(&mut host, row, button, now)
                .unwrap(),
            RowTarget::Panel(id) => self
                .buttons
                .entry(id)
                .or_insert_with(|| PanelRowButtons::new(id))
                .run_action(&mut host, button, now)
                .unwrap(),
        };
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum RowTarget {
    Panel(LintPanelRowId),
    Tooltip(TooltipId, usize),
}

fn row_element(target: RowTarget, d: &Diagnostic, cx: &Context<Live>) -> impl IntoElement + use<> {
    div()
        .id(match target {
            RowTarget::Panel(id) => id.to_string(),
            RowTarget::Tooltip(id, row) => format!("{id:?}-{row}"),
        })
        .map(|r| match target {
            RowTarget::Panel(id) => r.on_click(cx.listener(move |s, _, _, cx| s.select(id, cx))),
            _ => r,
        })
        .flex()
        .child(String::from_utf16_lossy(&d.message))
        .children(
            d.actions
                .iter()
                .zip(lint_panel_action_keys(d))
                .enumerate()
                .map(|(button, (a, key))| {
                    let key = key.filter(|_| matches!(target, RowTarget::Panel(_)));
                    let label = a.button_label(key);
                    div()
                        .id(("fix", button))
                        .role(gpui::Role::Button)
                        .aria_label(String::from_utf16_lossy(&label.accessible_name))
                        .w(px(100.))
                        .h(px(26.))
                        .bg(rgb(0x75a4c6))
                        .child(String::from_utf16_lossy(&a.name))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, win, cx| {
                                win.prevent_default();
                                s.button(target, button, win, cx)
                            }),
                        )
                        .on_click(cx.listener(move |s, _, win, cx| {
                            win.prevent_default();
                            cx.stop_propagation();
                            s.button(target, button, win, cx);
                            if let RowTarget::Panel(id) = target {
                                s.select(id, cx);
                            }
                        }))
                }),
        )
}
impl Render for Live {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.arm(win, cx);
        let cells = self
            .view
            .state()
            .text()
            .to_units()
            .into_iter()
            .enumerate()
            .map(|(pos, unit)| {
                div()
                    .id(("cell", pos))
                    .w(px(20.))
                    .h(px(30.))
                    .child(String::from_utf16_lossy(&[unit]))
                    .on_hover(cx.listener(move |s, over, _, cx| {
                        if *over {
                            s.show(pos, cx);
                        }
                    }))
            });
        let panel = get_lint_panel(&self.view);
        self.buttons
            .retain(|id, _| panel.is_some_and(|p| p.presentation().diagnostic(*id).is_some()));
        let panel = panel.map(|panel| {
            div()
                .absolute()
                .left_0()
                .top(px(80.))
                .w(px(180.))
                .h(px(28.))
                .bg(rgb(
                    if panel.presentation().active_descendant == self.initial_row {
                        0xb2cf85
                    } else {
                        0xc4e099
                    },
                ))
                .track_focus(&self.list)
                .children(panel.presentation().rows.iter().filter_map(|row| {
                    let codemirror_rs::lint::LintPanelRowContent::Diagnostic(d) = &row.content
                    else {
                        return None;
                    };
                    Some(row_element(RowTarget::Panel(row.id), d, cx))
                }))
        });
        let tip = self.active().map(|(id, plan)| {
            div().absolute().top(px(30.)).left_0().children(
                plan.tooltip()
                    .diagnostics
                    .iter()
                    .enumerate()
                    .map(|(row, d)| row_element(RowTarget::Tooltip(id, row), d, cx)),
            )
        });
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .on_key_down(cx.listener(Self::key))
            .child(div().flex().track_focus(&self.editor).children(cells))
            .children(panel)
            .children(tip)
    }
}
fn main() {
    let mode = std::env::args().nth(1);
    let hover = mode.as_deref() == Some("--hover-read-only");
    let remount = mode.as_deref() == Some("--remount-button");
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs lint live");
                cx.new(|cx| Live::new(win, cx, hover, remount))
            })
            .unwrap();
        },
    );
}
