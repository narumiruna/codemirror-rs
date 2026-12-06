use std::{sync::LazyLock, time::Instant};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, MapMode, StateEffectType, StateField, Text,
    Transaction,
    collab::{
        CollabConfig, Update, collab, get_client_id, get_synced_version, rebase_updates,
        receive_updates, sendable_updates,
    },
    setup::{SetupEditor, minimal_setup},
    theme_one_dark::{one_dark, selection_paint, view_style},
    view::{
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        selection_layers::{
            DrawSelectionOptions, SelectionGeometry, SelectionPlatform, draw_selection,
        },
    },
};
use gpui::{
    Bounds, Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Render,
    TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*, px, rgba, size,
};

use crate::layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel};

const SOURCE: &str = "🦀";
const SEPARATION: f64 = 80.;

static SHARE_MARK: LazyLock<StateEffectType<usize>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|pos, changes| {
        changes.map_pos(*pos, Assoc::After, MapMode::Simple)
    })
});
static MARK: LazyLock<StateField<Option<usize>>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(None),
        |pos, update| {
            let mapped =
                pos.and_then(|pos| update.changes().map_pos(pos, Assoc::After, MapMode::Simple));
            Ok(update
                .transaction()
                .effects()
                .iter()
                .find_map(|effect| effect.get(&SHARE_MARK).copied())
                .or(mapped))
        },
    )
});

fn mark_position(state: &EditorState) -> Option<usize> {
    *state.context().field(&MARK).unwrap().unwrap()
}

pub struct CollabProbe {
    panes: [SetupEditor<()>; 2],
    focus: [FocusHandle; 2],
    layout: [Option<Layout>; 2],
    active: usize,
    authority: Text,
    accepted: Vec<Update>,
    stale_b: Option<(usize, Vec<Update>)>,
    started: Instant,
    is_first_frame: bool,
}

impl CollabProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = [cx.focus_handle(), cx.focus_handle()];
        focus[0].focus(window, cx);
        let panes = ["A", "B"].map(|id| {
            let state = EditorState::create_from_text(
                Text::new(SOURCE),
                Some(EditorSelection::single(SOURCE.len(), SOURCE.len())),
                Extension::group([
                    one_dark(),
                    draw_selection(DrawSelectionOptions {
                        cursor_blink_rate: Some(0),
                        ..Default::default()
                    }),
                    MARK.extension(),
                    collab(CollabConfig::new(id, 0).with_shared_effects(|tx| {
                        tx.effects()
                            .iter()
                            .filter(|effect| effect.get(&SHARE_MARK).is_some())
                            .cloned()
                            .collect()
                    })),
                ]),
            )
            .unwrap();
            let mut setup = minimal_setup(state, KeyPlatform::Linux);
            setup.view_mut().set_focus(id == "A", ()).unwrap();
            setup
        });
        Self {
            panes,
            focus,
            layout: [None, None],
            active: 0,
            authority: Text::new(SOURCE),
            accepted: Vec::new(),
            stale_b: None,
            started: Instant::now(),
            is_first_frame: true,
        }
    }

    fn draft(&self, index: usize) -> (usize, Vec<Update>) {
        let state = self.panes[index].view().state();
        (
            get_synced_version(state).unwrap(),
            sendable_updates(state).unwrap(),
        )
    }

    fn publish(&mut self, (version, draft): (usize, Vec<Update>)) {
        let next = rebase_updates(&draft, &self.accepted[version..]).unwrap();
        assert_eq!(next.len(), 1);
        for update in next {
            update.apply_to(&mut self.authority).unwrap();
            self.accepted.push(update);
        }
    }

    fn receive(&mut self, index: usize) {
        let (version, _) = self.draft(index);
        let view = self.panes[index].view_mut();
        let receipt = receive_updates(view.state(), version, &self.accepted[version..]).unwrap();
        view.update(receipt, (), |_| (None, ())).unwrap();
    }

    fn pane_report(&self, index: usize) -> String {
        let view = self.panes[index].view();
        let state = view.state();
        let (version, outgoing) = self.draft(index);
        let queue = outgoing
            .iter()
            .map(|update| {
                let origin = update.origin_context().unwrap();
                let origin_text = origin.start_text().as_str();
                let edits = update
                    .changes()
                    .changes()
                    .map(|(range, text)| format!("{}..{}:{}", range.start, range.end, text))
                    .collect::<Vec<_>>()
                    .join("+");
                let effect = update
                    .effects()
                    .iter()
                    .filter_map(|effect| effect.get(&SHARE_MARK))
                    .map(|pos| format!("@{pos}"))
                    .collect::<String>();
                format!("{origin_text}>{edits}{effect}")
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{}={}/{}@{}:{}:{}[{}]~{}",
            get_client_id(state).unwrap(),
            state.text().as_str(),
            state.selection().main().head(),
            version,
            view.undo_depth(),
            view.redo_depth(),
            queue,
            mark_position(state).map_or_else(|| "-".into(), |pos| pos.to_string())
        )
    }

    fn report(&self, event: &str, window: &Window) {
        let focused = ["A", "B"][self
            .focus
            .iter()
            .position(|focus| focus.is_focused(window))
            .unwrap()];
        println!(
            "collab={event} authority={}@{} focused={focused} {} {}",
            self.authority.as_str(),
            self.accepted.len(),
            self.pane_report(0),
            self.pane_report(1)
        );
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let label = match key {
            "f12" => {
                cx.quit();
                return;
            }
            "f2" => {
                self.publish(self.draft(0));
                self.receive(0);
                "ack-a"
            }
            "f3" => {
                self.receive(1);
                "peer-a"
            }
            "f4" => {
                let stale = self.stale_b.take().unwrap();
                assert!(stale.0 < self.accepted.len());
                self.publish(stale);
                self.receive(0);
                self.receive(1);
                "ack-b"
            }
            "f5" => {
                self.publish(self.draft(self.active));
                self.receive(0);
                self.receive(1);
                "sync"
            }
            "f6" => {
                let view = self.panes[0].view_mut();
                let mark = view.state().text().len();
                view.update(
                    Transaction::default().with_effects([SHARE_MARK.of(mark)]),
                    (),
                    |_| (None, ()),
                )
                .unwrap();
                "mark"
            }
            "f7" => {
                self.publish(self.draft(0));
                self.receive(0);
                self.receive(1);
                "sync-mark"
            }
            "z" | "y" if mods.control => {
                let stroke = KeyEvent::new(
                    key,
                    KeyModifiers {
                        control: true,
                        ..Default::default()
                    },
                );
                assert!(
                    self.panes[self.active]
                        .key_event(stroke, self.started.elapsed(), ())
                        .unwrap()
                        .0
                        .handled
                );
                if key == "z" { "undo" } else { "redo" }
            }
            "x" | "y" => {
                assert!(
                    self.panes[self.active]
                        .insert_text(key, self.started.elapsed(), ())
                        .unwrap()
                );
                if self.active == 1 {
                    self.stale_b = Some(self.draft(1));
                }
                "type"
            }
            _ => return,
        };
        self.report(label, window);
        cx.notify();
    }

    fn click(
        &mut self,
        index: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus[index].focus(window, cx);
        self.active = index;
        for (i, setup) in self.panes.iter_mut().enumerate() {
            setup.view_mut().set_focus(i == index, ()).unwrap();
        }
        let x = f64::from(f32::from(event.position.x));
        let hit = self.layout[index]
            .as_ref()
            .unwrap()
            .hit(x, TEXT_TOP + ROW_HEIGHT / 2.)
            .unwrap();
        let view = self.panes[index].view_mut();
        view.update(
            Transaction::default()
                .with_selection(EditorSelection::single(hit.position, hit.position)),
            (),
            |_| (None, ()),
        )
        .unwrap();
        self.report("click", window);
        cx.notify();
    }
}

impl Render for CollabProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::key));
        for index in 0..2 {
            let view = self.panes[index].view();
            let state = view.state();
            let colors = view_style(state).unwrap().editor;
            let focused = self.focus[index].is_focused(window);
            let marker = selection_paint(state, focused, SelectionPlatform::Default).drawn_cursor;
            let mut layout = Layout::new(
                window,
                state.text(),
                &[TextRun {
                    len: state.text().len(),
                    font: gpui::font("DejaVu Sans Mono"),
                    color: rgba(colors.foreground.rgba32()).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                false,
            );
            let caret = layout
                .caret_rect(state.selection().main().head(), Assoc::After)
                .unwrap();
            let line = layout.line.clone();
            self.layout[index] = Some(layout);
            let offset = index as f64 * SEPARATION;
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .top(pixel(offset))
                    .w(px(320.))
                    .h(px(76.))
                    .bg(rgba(colors.background.rgba32()))
                    .track_focus(&self.focus[index])
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            this.click(index, event, window, cx)
                        }),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |_, (), window, cx| {
                                if let Some(marker) = marker.filter(|_| focused) {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(pixel(caret.left), pixel(caret.top + offset)),
                                            size(px(1.), pixel(caret.bottom - caret.top)),
                                        ),
                                        rgba(marker.rgba32()),
                                    ));
                                }
                                line.paint(
                                    point(pixel(TEXT_LEFT), pixel(TEXT_TOP + offset)),
                                    pixel(ROW_HEIGHT),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                )
                                .unwrap();
                            },
                        )
                        .size_full(),
                    ),
            );
        }
        if self.is_first_frame {
            self.is_first_frame = false;
            self.report("initial", window);
        }
        root.child(super::scene_marker())
    }
}
