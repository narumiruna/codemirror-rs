use codemirror_rs::{
    Assoc, EditorState, MapMode, Text,
    merge::{CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side, merge_change_paint},
    transaction_filter,
};
use gpui::{
    Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Render, Window, div, prelude::*,
    px, rgb,
};

const SHARED: &str = "common one\ncommon two\ncommon three\ncommon four\ncommon five\ncommon six\ncommon seven\ncommon eight";
const ROW: f32 = 22.;
const TOP: f32 = 10.;

fn filtered_pane(source: String) -> EditorState {
    EditorState::create_from_text(
        Text::new(source),
        None,
        transaction_filter(|state, transaction| {
            if transaction.is_user_event("revert") {
                let length = state.text().len();
                assert!(
                    transaction
                        .changes()
                        .map_pos_mode(length, Assoc::After, MapMode::Simple)
                        .is_some()
                );
                assert!(
                    transaction
                        .changes()
                        .map_pos_mode(length + 1, Assoc::After, MapMode::Simple)
                        .is_none(),
                    "the revert proposal includes positions past EOF"
                );
            }
            Ok(transaction)
        }),
    )
    .unwrap()
}

pub struct MergeProbe {
    view: MergeView,
    focus: FocusHandle,
}

impl MergeProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = MergeView::new(
            filtered_pane(format!("header\nold é\n{SHARED}\nold tail\nfinal")),
            filtered_pane(format!("header\nnew 猫\nadded\n{SHARED}\nnew tail\nfinal")),
            MergeViewConfig {
                revert_to: Some(Side::B),
                collapse_unchanged: Some(CollapseConfig {
                    margin: 1,
                    min_size: 2,
                }),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        let probe = Self { view, focus };
        probe.report("initial");
        probe
    }

    fn row_at(&self, side: Side, at: usize) -> Option<usize> {
        self.view
            .projection()
            .rows(side)
            .iter()
            .position(|row| match row {
                ProjectionRow::Line { range, .. } | ProjectionRow::Collapsed { range, .. } => {
                    range.contains(&at) || range.start == at
                }
                ProjectionRow::Spacer { at: start } => *start == at,
            })
    }

    fn common_row(&self, side: Side) -> usize {
        let at = self
            .view
            .state(side)
            .text()
            .as_str()
            .find("common one")
            .unwrap();
        // A pane may have a spacer at the same anchor as the shared line.
        self.view
            .projection()
            .rows(side)
            .iter()
            .position(|row| matches!(row,ProjectionRow::Line {range,..} if range.start==at))
            .unwrap()
    }

    fn controls(&self) -> Vec<codemirror_rs::merge::MeasuredRevertControl> {
        self.view
            .plan_revert_controls(
                [
                    0..self.view.state(Side::A).text().len(),
                    0..self.view.state(Side::B).text().len(),
                ],
                |at| Some(self.row_at(Side::A, at)? as f64 * f64::from(ROW)),
            )
            .unwrap()
    }

    fn report(&self, event: &str) {
        let [a, b] = [Side::A, Side::B].map(|side| {
            let state = self.view.state(side);
            self.view
                .projection()
                .rows(side)
                .iter()
                .filter_map(|row| match row {
                    ProjectionRow::Line { range, .. } => {
                        Some(state.text().slice(range.clone()).unwrap().to_owned())
                    }
                    ProjectionRow::Collapsed { lines, .. } => Some(state.phrase(
                        "$ unchanged lines",
                        &[&(lines.end - lines.start).to_string()],
                    )),
                    ProjectionRow::Spacer { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("|")
        });
        let arrows: String = self
            .controls()
            .iter()
            .map(|control| if control.points_left { '⇜' } else { '⇝' })
            .collect();
        let order = if self.view.config().first == Side::A {
            "AB"
        } else {
            "BA"
        };
        println!(
            "merge={event} order={order} chunks={} arrows={arrows} synced={} A=[{a}] B=[{b}]",
            self.view.chunks().len(),
            self.common_row(Side::A) == self.common_row(Side::B)
        );
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut config = self.view.config();
        match event.keystroke.key.as_str() {
            "f2" => config.first = Side::B,
            "f3" => config.revert_to = Some(Side::A),
            "f12" => {
                cx.quit();
                return;
            }
            _ => return,
        }
        self.view.reconfigure(config);
        self.report(&event.keystroke.key);
        cx.notify();
    }
}

impl Render for MergeProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let first = self.view.config().first;
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x000000))
            .font_family("DejaVu Sans Mono")
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key));
        for (side, left, color) in [
            (
                first,
                12.,
                if first == Side::A { 0xee4433 } else { 0x22bb22 },
            ),
            (
                first.other(),
                330.,
                if first == Side::A { 0x22bb22 } else { 0xee4433 },
            ),
        ] {
            let state = self.view.state(side);
            let paint = merge_change_paint(state, 0..state.text().len(), true)
                .unwrap()
                .unwrap();
            for (index, row) in self.view.projection().rows(side).iter().enumerate() {
                let y = TOP + index as f32 * ROW;
                let element = div()
                    .absolute()
                    .left(px(left))
                    .top(px(y))
                    .w(px(250.))
                    .h(px(ROW));
                match row {
                    ProjectionRow::Line { range, .. } => {
                        if paint.lines.binary_search(&range.start).is_ok() {
                            root = root.child(
                                div()
                                    .absolute()
                                    .left(px(left))
                                    .top(px(y))
                                    .w(px(3.))
                                    .h(px(ROW))
                                    .bg(rgb(color)),
                            );
                        }
                        root = root.child(
                            element
                                .pl(px(6.))
                                .child(state.text().slice(range.clone()).unwrap().to_owned()),
                        );
                    }
                    ProjectionRow::Collapsed { range, lines } => {
                        let at = range.start;
                        let label = state.phrase(
                            "$ unchanged lines",
                            &[&(lines.end - lines.start).to_string()],
                        );
                        root = root.child(
                            element
                                .pl(px(6.))
                                .bg(rgb(0xf3f3f3))
                                .child(label)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        assert!(this.view.expand(side, at));
                                        this.report(if side == Side::A {
                                            "expand-a"
                                        } else {
                                            "expand-b"
                                        });
                                        cx.notify();
                                    }),
                                ),
                        );
                    }
                    ProjectionRow::Spacer { .. } => {}
                }
            }
        }
        for control in self.controls() {
            let index = control.control.chunk;
            root = root.child(
                div()
                    .absolute()
                    .left(px(284.))
                    .top(px(TOP + control.top as f32))
                    .w(px(32.))
                    .h(px(ROW))
                    .child(if control.points_left { "⇜" } else { "⇝" })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            assert!(this.view.revert(index).unwrap());
                            this.report("revert");
                            cx.notify();
                        }),
                    ),
            );
        }
        root.child(super::scene_marker())
    }
}
