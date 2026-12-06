use std::{cell::RefCell, rc::Rc, time::Instant};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Text, Transaction,
    setup::{SetupEditor, basic_setup},
    theme_one_dark::{drop_cursor_color, one_dark, selection_paint, view_style},
    view::{
        TextDrop, TextDropPayload, TextDropTarget,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        selection_layers::{
            SelectionGeometry, SelectionPlatform, drop_cursor_marker, drop_cursor_position,
            set_drop_cursor,
        },
    },
};
use gpui::{
    Bounds, Context, DragMoveEvent, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Render,
    TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*, px, rgba, size,
};

use crate::layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel};

const WIDTH: f32 = 320.;
const HEIGHT: f32 = 52.;
#[derive(Clone, Default)]
struct Offer(Rc<RefCell<Option<String>>>);

struct DragPreview;
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

pub struct DragProbe {
    setup: SetupEditor<()>,
    focus: FocusHandle,
    layout: Option<Layout>,
    last: &'static str,
    started: Instant,
    active: bool,
    initial: bool,
}

impl DragProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let state = EditorState::create_from_text(
            Text::new("aé b"),
            Some(EditorSelection::single(1, 3)),
            one_dark(),
        )
        .unwrap();
        let mut setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        setup.view_mut().set_focus(true, ()).unwrap();
        Self {
            setup,
            focus,
            layout: None,
            last: "-",
            started: Instant::now(),
            active: false,
            initial: true,
        }
    }

    fn apply(&mut self, tx: Transaction) {
        self.setup
            .view_mut()
            .update(tx, (), |_| (None, ()))
            .unwrap();
    }

    fn place_cursor(&mut self, at: Option<usize>) -> bool {
        let Some(effect) = set_drop_cursor(self.setup.view().state(), at).unwrap() else {
            return false;
        };
        self.apply(Transaction::default().with_effects([effect]));
        true
    }

    fn report(&self, name: &str, detail: &str, window: &Window) {
        let view = self.setup.view();
        let state = view.state();
        let main = state.selection().main();
        let cursor = drop_cursor_position(state).map_or_else(|| "-".into(), |pos| pos.to_string());
        println!(
            "drag={name} text={} anchor={} head={} cursor={cursor} history={}:{} event={} detail={detail} focused={}",
            state.text().as_str(),
            main.anchor(),
            main.head(),
            view.undo_depth(),
            view.redo_depth(),
            self.last,
            self.focus.is_focused(window)
        );
    }

    fn start(&mut self, offer: &Offer, window: &Window) {
        let text = self.setup.view_mut().start_text_drag(None).unwrap();
        self.active = true;
        self.report("start", &text, window);
        *offer.0.borrow_mut() = Some(text);
    }

    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !(0. ..WIDTH).contains(&x) || !(0. ..HEIGHT).contains(&y) {
            return None;
        }
        Some(
            self.layout
                .as_ref()?
                .hit(f64::from(x), f64::from(y))?
                .position,
        )
    }

    fn drag_over(
        &mut self,
        event: &DragMoveEvent<Offer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        let at = self.hit(position.x.into(), position.y.into());
        if self.place_cursor(at) {
            if at.is_some() {
                self.report("over", "-", window);
            }
            cx.notify();
        }
    }

    fn finish(&mut self, offer: &Offer, window: &mut Window, cx: &mut Context<Self>) {
        let position = window.mouse_position();
        let at = self.hit(position.x.into(), position.y.into()).unwrap();
        let mods = window.modifiers();
        let target = TextDropTarget {
            position: at,
            platform: KeyPlatform::Linux,
            modifiers: KeyModifiers {
                control: mods.control,
                ..Default::default()
            },
        };
        let payload = offer.0.borrow_mut().take().unwrap();
        self.place_cursor(None);
        let result = self
            .setup
            .view_mut()
            .prepare_text_drop(target, TextDropPayload::LocalText(&payload))
            .unwrap();
        let TextDrop::Apply(tx) = result else {
            panic!("expected an accepted local drop")
        };
        let key = if tx.is_user_event("move.drop") {
            self.last = "move.drop";
            "move"
        } else {
            assert!(tx.is_user_event("input.drop"));
            self.last = "input.drop";
            "copy"
        };
        self.focus.focus(window, cx);
        self.apply(tx);
        self.active = false;
        self.report(key, "-", window);
        cx.notify();
    }

    fn cancel(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        self.setup.view_mut().end_text_drag();
        self.place_cursor(None);
        self.active = false;
        self.report("cancel", "-", window);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "f12" => cx.quit(),
            "z" if event.keystroke.modifiers.control => {
                let key = KeyEvent::new(
                    "z",
                    KeyModifiers {
                        control: true,
                        ..Default::default()
                    },
                );
                assert!(
                    self.setup
                        .key_event(key, self.started.elapsed(), ())
                        .unwrap()
                        .0
                        .handled
                );
                self.last = "undo";
                self.report("undo", "-", window);
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for DragProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.setup.view().state();
        let colors = view_style(state).unwrap().editor;
        let text = state.text();
        let mut layout = Layout::new(
            window,
            text,
            &[TextRun {
                len: text.len(),
                font: gpui::font("DejaVu Sans Mono"),
                color: rgba(colors.foreground.rgba32()).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            false,
        );
        let selection = layout.selection_rects(state.selection().main().range());
        let cursor = drop_cursor_marker(state, |pos| layout.caret_rect(pos, Assoc::After));
        let fill_color = selection_paint(state, true, SelectionPlatform::Default)
            .drawn_selection
            .unwrap();
        let cursor_color = drop_cursor_color(state);
        if self.initial {
            self.initial = false;
            let rect = selection[0];
            let end = layout.caret_rect(text.len(), Assoc::After).unwrap();
            println!(
                "shape-drag {} {}",
                ((rect.left + rect.right) / 2.).round() as i32,
                end.left.round() as i32
            );
            self.report("initial", "-", window);
        }
        let line = layout.line.clone();
        self.layout = Some(layout);
        let paint_selection = selection.clone();
        let zone = div()
            .id("text-drop-zone")
            .relative()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(Self::finish))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.cancel(window, cx)),
            )
            .on_drag_move(cx.listener(Self::drag_over))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, app| {
                        for rect in paint_selection {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(pixel(rect.left), pixel(rect.top)),
                                    size(
                                        pixel(rect.right - rect.left),
                                        pixel(rect.bottom - rect.top),
                                    ),
                                ),
                                rgba(fill_color.rgba32()),
                            ));
                        }
                        line.paint(
                            point(pixel(TEXT_LEFT), pixel(TEXT_TOP)),
                            pixel(ROW_HEIGHT),
                            TextAlign::Left,
                            None,
                            window,
                            app,
                        )
                        .unwrap();
                        if let Some(marker) = cursor {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(pixel(marker.left.round()), pixel(marker.top)),
                                    size(px(1.), pixel(marker.height)),
                                ),
                                rgba(cursor_color.rgba32()),
                            ));
                        }
                    },
                )
                .size_full(),
            );
        let entity = cx.entity().downgrade();
        let source = selection.first().map(|rect| {
            div()
                .id("drag-source")
                .absolute()
                .left(pixel(rect.left))
                .top(pixel(rect.top))
                .w(pixel(rect.right - rect.left))
                .h(pixel(rect.bottom - rect.top))
                .on_drag(Offer::default(), move |offer, _, window, app| {
                    entity
                        .update(app, |view, _| view.start(offer, window))
                        .unwrap();
                    app.new(|_| DragPreview)
                })
        });
        div()
            .relative()
            .size_full()
            .bg(rgba(colors.background.rgba32()))
            .child(zone.children(source))
            .child(super::scene_marker())
    }
}
