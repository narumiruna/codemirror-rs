use std::time::Instant;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Transaction,
    lint::{
        Action, Diagnostic, LintPanelKeyAction, LintPanelRowContent, LintPanelRowId, LintState,
        LintTooltipPlan, Severity, bind_lint_navigation_hover, diagnostic_count,
        lint_hover_tooltip, lint_panel_active_mark, lint_panel_key_action, lint_panel_presentation,
        plan_lint_panel_button, plan_lint_panel_row_selection, plan_lint_tooltip_at,
        set_diagnostics_for,
    },
    setup::{SetupEditor, basic_setup},
    theme_one_dark::{Color, one_dark, panel_style, tooltip_surface_colors},
    view::{
        keymap::{KeyEvent, KeyPlatform},
        panels::PanelPlacement,
        selection_layers::SelectionGeometry,
        tooltips::{HoverPointer, HoverSession, HoverSide, HoverTarget, Tooltip, TooltipId},
    },
};
use gpui::{
    Context, FocusHandle, MouseButton, Role, WeakEntity, Window, div, prelude::*, px, rgb, rgba,
};

use crate::{
    PaintProbe,
    layout::{Layout, ROW_HEIGHT, TEXT_TOP, pixel},
};

pub struct LintProbe {
    pub focus: FocusHandle,
    hover: HoverSession,
    pointer: Option<(f64, f64)>,
    timer: Option<Instant>,
    tip: Option<BodyTip>,
}

struct BodyTip {
    id: TooltipId,
    plan: LintTooltipPlan,
    messages: Vec<String>,
}

impl BodyTip {
    fn new(id: TooltipId, plan: LintTooltipPlan, setup: &SetupEditor<()>) -> Self {
        let messages = plan
            .tooltip()
            .diagnostics
            .iter()
            .map(|d| {
                d.render_message
                    .as_ref()
                    .and_then(|r| r.render(setup.view()))
                    .unwrap_or_else(|| d.message.clone())
            })
            .collect();
        Self { id, plan, messages }
    }
}

impl LintProbe {
    fn active_tip(&self, state: &EditorState) -> Option<(&BodyTip, usize)> {
        let section = lint_hover_tooltip().active(state)?;
        let section = section.tooltips().first()?;
        Some((
            self.tip.as_ref().filter(|tip| tip.id == section.id())?,
            section.pos,
        ))
    }

    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            hover: HoverSession::default(),
            pointer: None,
            timer: None,
            tip: None,
        }
    }

    pub fn start(overlap: bool) -> SetupEditor<()> {
        let state = EditorState::with_extensions("aéb céd", one_dark()).unwrap();
        let mut setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        let mut first = Diagnostic::new(1..3, Severity::Error, "first");
        if overlap {
            first.actions.push(Action::new("Remove", |_, range| {
                Ok(Transaction::new(ChangeSet::single(Change::new(range, ""))?))
            }));
        }
        let mut second = Diagnostic::new(
            if overlap { 1..3 } else { 6..8 },
            Severity::Warning,
            "second",
        );
        second.actions.push(Action::new("Replace", |_, range| {
            Ok(
                Transaction::new(ChangeSet::single(Change::new(range, "猫"))?)
                    .with_user_event("input.fix"),
            )
        }));
        let publish = set_diagnostics_for(setup.view().state(), vec![first, second]);
        update(&mut setup, publish);
        setup
    }

    pub fn status(&self, state: &EditorState, editor: &FocusHandle, window: &Window) -> String {
        let lint = LintState::get(state).unwrap();
        let panel = if lint.panel_open() { "open" } else { "closed" };
        let focus = if self.focus.is_focused(window) {
            "list"
        } else if editor.is_focused(window) {
            "editor"
        } else {
            "other"
        };
        let rows = if lint.panel_open() {
            lint.panel_diagnostics()
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>()
                .join(",")
        } else {
            String::new()
        };
        let active = lint_panel_active_mark(state)
            .map_or_else(|| "-".into(), |mark| format!("{}..{}", mark.from, mark.to));
        let hover = self
            .active_tip(state)
            .map_or_else(|| "-".into(), |(tip, _)| tip.messages.join(","));
        format!(
            " lint panel={panel} focus={focus} count={} active={active} rows=[{rows}] hover={hover}",
            diagnostic_count(state)
        )
    }

    pub fn panel(
        &self,
        setup: &SetupEditor<()>,
        entity: WeakEntity<PaintProbe>,
    ) -> Option<impl IntoElement + use<>> {
        let panel = lint_panel_presentation(setup.view())?;
        let paint = panel_style(setup.view().state(), PanelPlacement::Bottom);
        let rows = panel.rows.iter().map(|row| {
            let id = row.id;
            let diagnostic = match &row.content {
                LintPanelRowContent::Diagnostic(diagnostic) => diagnostic,
                LintPanelRowContent::Empty(message) => {
                    return div()
                        .id(id.to_string())
                        .role(Role::ListBoxOption)
                        .child(message.clone());
                }
            };
            let selected = panel.active_descendant == Some(id);
            let entity = entity.clone();
            let color = match diagnostic.severity {
                Severity::Error => 0xdd1111,
                Severity::Warning => 0xffa500,
                Severity::Info => 0x999999,
                Severity::Hint => 0x6666dd,
            };
            let buttons = diagnostic
                .actions
                .iter()
                .enumerate()
                .map(|(index, action)| {
                    let press = entity.clone();
                    let click = entity.clone();
                    div()
                        .ml(px(10.))
                        .px(px(4.))
                        .border_1()
                        .border_color(rgba(paint.foreground.rgba32()))
                        .id(("action", index))
                        .role(Role::Button)
                        .aria_label(action.name.clone())
                        .child(action.name.clone())
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let _ = press
                                .update(cx, |view, cx| view.lint_button(id, index, window, cx));
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = click.update(cx, |view, cx| {
                                view.lint_button(id, index, window, cx);
                                view.select_lint_row(id, window, cx);
                            });
                        })
                })
                .collect::<Vec<_>>();
            div()
                .relative()
                .h(px(24.))
                .w_full()
                .pl(px(9.))
                .bg(if selected {
                    rgba(0x3e44_51ff)
                } else {
                    rgba(paint.background.rgba32())
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(px(5.))
                        .bg(rgb(color)),
                )
                .flex()
                .items_center()
                .child(diagnostic.message.clone())
                .children(buttons)
                .id(id.to_string())
                .role(Role::ListBoxOption)
                .aria_selected(selected)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = entity.update(cx, |view, cx| view.select_lint_row(id, window, cx));
                })
        });
        let list = div()
            .absolute()
            .top(px(92.))
            .left(px(12.))
            .w(px(210.))
            .h(px(70.))
            .bg(rgba(paint.background.rgba32()))
            .text_color(rgba(paint.foreground.rgba32()))
            .children(rows)
            .track_focus(&self.focus)
            .id("lint-list")
            .role(Role::ListBox)
            .aria_label(panel.list_label.clone());
        Some(list)
    }

    pub fn tooltip(
        &self,
        state: &EditorState,
        layout: &mut Layout,
        entity: WeakEntity<PaintProbe>,
    ) -> Option<impl IntoElement + use<>> {
        let (tip, at) = self.active_tip(state)?;
        let rect = layout.caret_rect(at, Assoc::After)?;
        let colors = tooltip_surface_colors(state, Color::from_rgba32(0x0000_00ff));
        let rows = tip
            .plan
            .tooltip()
            .diagnostics
            .iter()
            .enumerate()
            .map(|(row, d)| {
                let buttons = d.actions.iter().enumerate().map(|(button, a)| {
                    let press = entity.clone();
                    let click = entity.clone();
                    let id = tip.id;
                    div()
                        .id(("lint-tip-button", button))
                        .role(Role::Button)
                        .aria_label(a.name.clone())
                        .ml(px(8.))
                        .child(a.name.clone())
                        .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                            win.prevent_default();
                            cx.stop_propagation();
                            let _ =
                                press.update(cx, |v, cx| v.lint_tip_button(id, row, button, cx));
                        })
                        .on_click(move |_, win, cx| {
                            win.prevent_default();
                            cx.stop_propagation();
                            let _ =
                                click.update(cx, |v, cx| v.lint_tip_button(id, row, button, cx));
                        })
                });
                div()
                    .id(("lint-tip-row", row))
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .child(tip.messages[row].clone())
                    .children(buttons)
            });
        Some(
            div()
                .absolute()
                .top(pixel(rect.bottom))
                .left(pixel(rect.left))
                .min_w(px(150.))
                .bg(rgba(colors.background.rgba32()))
                .text_color(rgba(colors.foreground.rgba32()))
                .children(rows)
                .on_mouse_move(|_, _, cx| cx.stop_propagation()),
        )
    }
}

fn text_hit(layout: &Layout, x: f64, y: f64) -> Option<HoverTarget> {
    if !(TEXT_TOP..TEXT_TOP + ROW_HEIGHT).contains(&y) {
        return None;
    }
    let hit = layout.hit(x, y)?;
    Some(HoverTarget {
        pos: hit.position,
        side: if hit.assoc == Assoc::Before {
            HoverSide::Before
        } else {
            HoverSide::After
        },
    })
}

pub fn active_rects(
    state: &EditorState,
    layout: &mut Layout,
) -> Vec<codemirror_rs::view::selection_layers::LayerRect> {
    lint_panel_active_mark(state)
        .map_or_else(Vec::new, |mark| layout.selection_rects(mark.from..mark.to))
}

fn update(setup: &mut SetupEditor<()>, transaction: Transaction) {
    setup
        .view_mut()
        .update(transaction, (), |_| (None, ()))
        .unwrap();
}

impl PaintProbe {
    pub fn activate_lint_navigation(&mut self, from: usize, to: usize) {
        let Some(lint) = &mut self.lint else {
            return;
        };
        if let Some((transaction, id, plan)) =
            bind_lint_navigation_hover(self.setup.view().state(), &mut lint.hover, from..to)
                .unwrap()
        {
            update(&mut self.setup, transaction);
            lint.tip = Some(BodyTip::new(id, plan, &self.setup));
            lint.hover
                .view_updated(self.setup.view().state(), Instant::now());
        }
    }

    fn lint_tip_button(
        &mut self,
        id: TooltipId,
        row: usize,
        button: usize,
        cx: &mut Context<Self>,
    ) {
        let state = self.setup.view().state();
        let Some(lint) = &mut self.lint else { return };
        if !lint.active_tip(state).is_some_and(|(tip, _)| tip.id == id) {
            return;
        }
        let tip = lint.tip.as_mut().unwrap();
        if let Some(tr) = tip
            .plan
            .plan_action(state, row, button, Instant::now())
            .unwrap()
        {
            update(&mut self.setup, tr);
            println!(
                "body-action row={row} button={button} doc={}",
                self.setup.view().state().text().as_str()
            );
            cx.notify();
        }
    }

    pub fn lint_motion(&mut self, x: f64, y: f64, window: &Window, cx: &mut Context<Self>) {
        let Some(lint) = self.lint.as_mut() else {
            return;
        };
        lint.pointer = Some((x, y));
        let hit = self
            .layout
            .as_ref()
            .and_then(|layout| text_hit(layout, x, y))
            .map(|hit| hit.pos);
        let state = self.setup.view().state();
        let now = Instant::now();
        let effects = lint.hover.pointer_move(
            state,
            now,
            HoverPointer {
                position: hit,
                range_position: hit,
                over_tooltip: false,
            },
        );
        if !effects.is_empty() {
            update(
                &mut self.setup,
                Transaction::default().with_effects(effects),
            );
            lint.hover.view_updated(self.setup.view().state(), now);
            cx.notify();
        }
        self.arm_lint_hover(window, cx);
    }

    fn arm_lint_hover(&mut self, window: &Window, cx: &mut Context<Self>) {
        let lint = self.lint.as_mut().unwrap();
        let Some(due) = lint.hover.next_deadline() else {
            return;
        };
        if lint.timer == Some(due) {
            return;
        }
        lint.timer = Some(due);
        cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor()
                .timer(due.saturating_duration_since(Instant::now()))
                .await;
            let _ = entity.update_in(cx, |view, window, cx| view.poll_lint_hover(due, window, cx));
        })
        .detach();
    }

    fn poll_lint_hover(&mut self, due: Instant, window: &Window, cx: &mut Context<Self>) {
        let Some(lint) = self.lint.as_mut().filter(|lint| lint.timer == Some(due)) else {
            return;
        };
        lint.timer = None;
        let now = Instant::now();
        let hit = lint.pointer.and_then(|(x, y)| {
            self.layout
                .as_ref()
                .and_then(|layout| text_hit(layout, x, y))
        });
        let state = self.setup.view().state();
        for request in lint.hover.poll(state, now, hit) {
            let side = if request.target.side == HoverSide::Before {
                Assoc::Before
            } else {
                Assoc::After
            };
            let plan = plan_lint_tooltip_at(state, request.target.pos, side).unwrap();
            let section = plan.as_ref().map(|p| {
                let mut t = Tooltip::new(p.tooltip().range.start);
                t.end = Some(p.tooltip().range.end);
                t.above = true;
                t
            });
            let id = section.as_ref().map(Tooltip::id);
            let tooltips = section.into_iter().collect();
            if let Some(effect) = lint
                .hover
                .complete(self.setup.view().state(), request, tooltips)
            {
                update(
                    &mut self.setup,
                    Transaction::default().with_effects([effect]),
                );
                lint.hover.view_updated(self.setup.view().state(), now);
                lint.tip = id
                    .zip(plan)
                    .map(|(id, plan)| BodyTip::new(id, plan, &self.setup));
                let status = lint.status(self.setup.view().state(), &self.focus, window);
                self.report("lint-hover", &status);
                cx.notify();
                break;
            }
        }
        self.arm_lint_hover(window, cx);
    }

    pub fn lint_key(
        &mut self,
        event: KeyEvent<'_>,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(lint) = self
            .lint
            .as_ref()
            .filter(|lint| lint.focus.is_focused(window))
        else {
            return false;
        };
        let Some(action) = lint_panel_key_action(self.setup.view().state(), event) else {
            return false;
        };
        match action {
            LintPanelKeyAction::Keep => {}
            LintPanelKeyAction::Select(transaction) => update(&mut self.setup, transaction),
            LintPanelKeyAction::FocusEditor => self.focus.focus(window, cx),
            LintPanelKeyAction::CloseAndFocusEditor(transaction) => {
                update(&mut self.setup, transaction);
                self.focus.focus(window, cx);
            }
            LintPanelKeyAction::RunAction { .. } => {
                if let Some(transaction) = action.plan_action(self.setup.view().state()).unwrap() {
                    update(&mut self.setup, transaction);
                }
            }
        }
        let status = lint.status(self.setup.view().state(), &self.focus, window);
        self.report(label, &status);
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn lint_button(
        &mut self,
        row: LintPanelRowId,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(transaction) =
            plan_lint_panel_button(self.setup.view(), row, index, Instant::now()).unwrap()
        {
            update(&mut self.setup, transaction);
            let status =
                self.lint
                    .as_ref()
                    .unwrap()
                    .status(self.setup.view().state(), &self.focus, window);
            self.report("lint-button", &status);
            cx.notify();
        }
    }

    fn select_lint_row(
        &mut self,
        row: LintPanelRowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lint = self.lint.as_ref().unwrap();
        if let Some(transaction) = plan_lint_panel_row_selection(self.setup.view(), row) {
            update(&mut self.setup, transaction);
        }
        let status = lint.status(self.setup.view().state(), &self.focus, window);
        self.report("lint-click", &status);
        cx.notify();
    }
}
