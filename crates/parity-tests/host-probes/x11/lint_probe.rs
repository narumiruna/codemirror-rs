use std::{sync::Arc, time::Instant};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Transaction,
    lint::{
        Action, Diagnostic, LintPanelKeyAction, LintState, Severity, diagnostic_count,
        lint_hover_tooltip, lint_panel_active_mark, lint_panel_key_action, lint_tooltip_at,
        plan_lint_navigation_hover, run_action, select_diagnostic, set_diagnostics_for,
    },
    setup::{SetupEditor, basic_setup},
    theme_one_dark::{Color, one_dark, panel_style, tooltip_surface_colors},
    view::{
        keymap::{KeyEvent, KeyPlatform},
        panels::PanelPlacement,
        selection_layers::SelectionGeometry,
        tooltips::{HoverPointer, HoverSession, HoverSide, HoverTarget, Tooltip},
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
}

impl LintProbe {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            hover: HoverSession::default(),
            pointer: None,
            timer: None,
        }
    }

    pub fn start() -> SetupEditor<()> {
        let state = EditorState::with_extensions("aéb céd", one_dark()).unwrap();
        let mut setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        let first = Diagnostic::new(1..3, Severity::Error, "first");
        let mut second = Diagnostic::new(6..8, Severity::Warning, "second");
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
        let hover = hover_label(state).map_or_else(|| "-".into(), |(_, label)| label);
        format!(
            " lint panel={panel} focus={focus} count={} active={active} rows=[{rows}] hover={hover}",
            diagnostic_count(state)
        )
    }

    pub fn panel(
        &self,
        state: &EditorState,
        entity: WeakEntity<PaintProbe>,
    ) -> Option<impl IntoElement + use<>> {
        let lint = LintState::get(state).filter(|lint| lint.panel_open())?;
        let paint = panel_style(state, PanelPlacement::Bottom);
        let selected = lint.selected().map(|row| &row.diagnostic);
        let rows = lint
            .panel_diagnostics()
            .into_iter()
            .enumerate()
            .map(|(i, diagnostic)| {
                let selected = selected.is_some_and(|current| Arc::ptr_eq(current, &diagnostic));
                let entity = entity.clone();
                let color = match diagnostic.severity {
                    Severity::Error => 0xdd1111,
                    Severity::Warning => 0xffa500,
                    Severity::Info => 0x999999,
                    Severity::Hint => 0x6666dd,
                };
                let label = diagnostic.message.clone();
                let actions = diagnostic
                    .actions
                    .iter()
                    .map(|action| action.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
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
                    .child(if actions.is_empty() {
                        label
                    } else {
                        format!("{label}  {actions}")
                    })
                    .id(("lint-row", i))
                    .role(Role::ListBoxOption)
                    .aria_selected(selected)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = entity
                            .update(cx, |view, cx| view.select_lint_row(&diagnostic, window, cx));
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
            .aria_label("Diagnostics");
        Some(list)
    }

    pub fn tooltip(
        &self,
        state: &EditorState,
        layout: &mut Layout,
    ) -> Option<impl IntoElement + use<>> {
        let (at, message) = hover_label(state)?;
        let rect = layout.caret_rect(at, Assoc::After)?;
        let colors = tooltip_surface_colors(state, Color::from_rgba32(0x0000_00ff));
        Some(
            div()
                .absolute()
                .top(pixel(rect.bottom))
                .left(pixel(rect.left))
                .w(px(150.))
                .h(px(32.))
                .bg(rgba(colors.background.rgba32()))
                .text_color(rgba(colors.foreground.rgba32()))
                .child(message),
        )
    }
}

fn hover_label(state: &EditorState) -> Option<(usize, String)> {
    let active = lint_hover_tooltip().active(state)?;
    let pos = active.tooltips().first()?.pos;
    let message = lint_tooltip_at(state, pos, Assoc::After)
        .unwrap()?
        .diagnostics
        .into_iter()
        .next()?
        .message;
    Some((pos, message))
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
        if let Some(transaction) =
            plan_lint_navigation_hover(self.setup.view().state(), &mut lint.hover, from..to)
                .unwrap()
        {
            update(&mut self.setup, transaction);
            lint.hover
                .view_updated(self.setup.view().state(), Instant::now());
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
            let result =
                lint_tooltip_at(self.setup.view().state(), request.target.pos, side).unwrap();
            let tooltips = result
                .into_iter()
                .map(|result| {
                    let mut tooltip = Tooltip::new(result.range.start);
                    tooltip.end = Some(result.range.end);
                    tooltip.above = true;
                    tooltip
                })
                .collect();
            if let Some(effect) = lint
                .hover
                .complete(self.setup.view().state(), request, tooltips)
            {
                update(
                    &mut self.setup,
                    Transaction::default().with_effects([effect]),
                );
                lint.hover.view_updated(self.setup.view().state(), now);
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
            LintPanelKeyAction::RunAction { diagnostic, index } => {
                if let Some(transaction) =
                    run_action(self.setup.view().state(), &diagnostic, index).unwrap()
                {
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

    fn select_lint_row(
        &mut self,
        row: &Arc<Diagnostic>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lint = self.lint.as_ref().unwrap();
        if let Some(transaction) = select_diagnostic(self.setup.view().state(), row) {
            update(&mut self.setup, transaction);
        }
        let status = lint.status(self.setup.view().state(), &self.focus, window);
        self.report("lint-click", &status);
        cx.notify();
    }
}
